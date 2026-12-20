use std::{fs, sync::Arc};
use serde_json::{json, Value};
use crate::{agent::runtime::{AgentExecutor, AgentTask}, config::{Config, MAX_REVIEW_ROUNDS}, domain::{GateRequest, Project, ProjectCreate, RevisionRequest, Role}, export::resources::resource_markdown, paths::safe_name, repository::Repository, AppError, Result};

#[derive(Clone)]
pub struct Workflow {
    pub repo: Repository,
    last_created: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
    pub agents: Arc<dyn AgentExecutor>,
    pub config: Config,
}

impl Workflow {
    const MAX_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;

    pub fn new(repo: Repository, agents: Arc<dyn AgentExecutor>, config: Config) -> Self { Self { repo, agents, config, last_created:Default::default() } }

    pub fn create(&self, data: &ProjectCreate) -> Result<Project> {
        match self.create_inner(data) {
            Ok(project)=>Ok(project),
            Err(error)=>{
                // 初始化失败时清掉半成品行，避免出现没有工作目录的僵尸项目。
                if let Some(id)=self.last_created.lock().take() { let _=self.repo.delete_project(&id); }
                Err(error)
            },
        }
    }

    fn create_inner(&self, data: &ProjectCreate) -> Result<Project> {
        let mut project=self.repo.create_project(data)?;
        *self.last_created.lock()=Some(project.id.clone());
        let root=self.config.output_dir.join(format!("{}-{}",safe_name(&data.name),&project.id[..8]));
        for path in ["assets/images","assets/diagrams","research","reviews","versions"] { fs::create_dir_all(root.join(path))?; }
        project.artifacts=json!({"working_dir":root});
        self.repo.update(&project.id,None,Some(project.artifacts.clone()),None,None,None)?;
        self.repo.event(&project.id,"stage","已创建项目；等待调研策划")?;
        let _=self.last_created.lock().take();
        Ok(project)
    }

    /// 审核文档项目：导入已撰写文档，直接进入结构审核，不经过五角色生成流程。
    pub fn create_audit(&self, data: &crate::domain::ProjectAuditCreate) -> Result<Project> {
        if data.markdown.trim().is_empty() { return Err(AppError::Invalid("导入的文档内容不能为空".into())); }
        if data.markdown.len()>Self::MAX_DOCUMENT_BYTES { return Err(AppError::Invalid("导入文档超过 2 MiB 限制".into())); }
        match self.create_audit_inner(data) {
            Ok(project)=>Ok(project),
            Err(error)=>{
                if let Some(id)=self.last_created.lock().take() { let _=self.repo.delete_project(&id); }
                Err(error)
            },
        }
    }

    fn create_audit_inner(&self, data: &crate::domain::ProjectAuditCreate) -> Result<Project> {
        let request=ProjectCreate{name:data.name.clone(),purpose:"导入已撰写文档进行结构审核".into(),references:"用户导入文档".into(),platform:data.platform.clone(),audience:data.audience.clone()};
        let mut project=self.repo.create_project(&request)?;
        *self.last_created.lock()=Some(project.id.clone());
        let root=self.config.output_dir.join(format!("{}-{}",safe_name(&data.name),&project.id[..8]));
        for path in ["assets/images","assets/diagrams","research","reviews","versions"] { fs::create_dir_all(root.join(path))?; }
        project.artifacts=json!({"working_dir":root,"project_type":"document_review"});
        self.repo.update(&project.id,None,Some(project.artifacts.clone()),None,None,None)?;
        self.repo.save_artifact(&project.id,"document",json!({"markdown":data.markdown}),"导入文档")?;
        fs::write(root.join("document.md"),&data.markdown)?;
        self.repo.update(&project.id,Some("audit_ready"),None,Some(None),None,None)?;
        self.repo.event(&project.id,"stage","已导入文档；等待结构审核")?;
        let _=self.last_created.lock().take();
        Ok(project)
    }

    pub async fn execute(&self, project_id: &str, stage: &str, feedback: &str) -> Result<Project> {
        let project=self.repo.require(project_id)?;
        if project.running() { return Err(AppError::Workflow("已有阶段正在执行，请等待完成".into())); }
        // 项目类型门禁：审核文档项目只可运行 audit；五角色项目不可运行 audit。
        let audit_type=project.artifacts.get("project_type").and_then(Value::as_str)==Some("document_review");
        if audit_type!=("audit"==stage) { return Err(AppError::Workflow(if audit_type {"审核文档项目只能执行结构审核（audit）".to_string()} else {"该阶段仅适用于审核文档项目".to_string()})); }
        let allowed=match stage {
            "research"=>matches!(project.status.as_str(),"research_review"|"interrupted"),
            "framework"=>matches!(project.status.as_str(),"framework_review"|"interrupted"),
            "revision_plan"=>matches!(project.status.as_str(),"revision_review"|"revision_planning"|"interrupted"),
            "document"=>matches!(project.status.as_str(),"framework_approved"|"interrupted"),
            "interaction"=>matches!(project.status.as_str(),"interaction"|"interrupted"),
            "resources"=>matches!(project.status.as_str(),"resources"|"interrupted"),
            "review"=>matches!(project.status.as_str(),"review"|"interrupted"),
            "revise"=>matches!(project.status.as_str(),"review"|"needs_human"),
            "audit"=>matches!(project.status.as_str(),"audit_ready"|"audit_done"|"interrupted"),
            _=>false,
        };
        if stage=="framework" && project.status=="research_review" { return Err(AppError::Workflow("调研意见尚未由用户确认".into())); }
        if stage=="document" && project.status=="framework_review" { return Err(AppError::Workflow("文档框架尚未由用户确认".into())); }
        if !allowed { return Err(AppError::Workflow(format!("当前状态 {} 不能执行 {}；请先完成或确认前置阶段",project.status,stage))); }
        // 原子抢占运行态：两个并发请求只会有一个成功，杜绝同项目双任务。
        if !self.repo.claim_running(project_id,stage)? { return Err(AppError::Workflow("已有阶段正在执行，请等待完成".into())); }
        let run_result=(|| -> Result<String> {
            self.repo.event(project_id,"stage",&format!("开始执行 {stage}"))?;
            let run_id=self.repo.create_run(project_id,stage,json!({}))?;
            if !feedback.is_empty() { self.repo.save_artifact(project_id,"feedback",json!({"stage":stage,"feedback":feedback}),feedback)?; }
            Ok(run_id)
        })();
        let run_id=match run_result {
            Ok(run_id)=>run_id,
            Err(error)=>{
                self.repo.update(project_id,Some("interrupted"),None,Some(Some(error.to_string())),None,None)?;
                self.repo.event(project_id,"error",&error.to_string())?;
                return Err(error);
            }
        };
        let result=self.execute_stage(&project,stage,feedback).await;
        match result {
            Ok(())=>{ self.repo.finish_run(&run_id,None)?; self.repo.event(project_id,"stage",&format!("完成 {stage}"))?; self.repo.require(project_id) },
            Err(error)=>{ self.repo.finish_run(&run_id,Some(&error.to_string()))?; self.repo.update(project_id,Some("interrupted"),None,Some(Some(error.to_string())),None,None)?; self.repo.event(project_id,"error",&error.to_string())?; Err(error) },
        }
    }

    async fn execute_stage(&self, project: &Project, stage: &str, feedback: &str) -> Result<()> {
        match stage {
            "research"=>self.research(project,feedback).await,
            "revision_plan"=>self.revision_plan(project,feedback).await,
            "framework"=>self.framework(project,feedback).await,
            "document"=>self.document(project,feedback).await,
            "interaction"=>self.interaction(project,feedback).await,
            "resources"=>self.resources(project,feedback).await,
            "review"=>self.review(project,feedback).await,
            "revise"=>self.revise(project,feedback).await,
            "audit"=>self.audit(project,feedback).await,
            _=>Err(AppError::Workflow("未知阶段".into())),
        }
    }

    /// 审核已导入文档：结构完整性 + 前后/与目的一致性，产出问题报告。
    async fn audit(&self, project: &Project, feedback: &str) -> Result<()> {
        let document=self.bounded_document(project)?;
        let instruction=format!(
            "审核以下已撰写文档（不生成新文档，只输出审核报告）。
审核任务：
1. 结构完整性：判断文档是否具备从「设计目的」开始的完整结构——至少检查设计目的、目标受众与平台、核心玩法/循环、系统规则、交互与反馈、边界与验收标准；缺失的写入 structure.missing_sections，并说明识别到的设计目的。
2. 前后一致性：逐节通读，找出前后矛盾、数值/规则冲突、引用错位，以及与设计目的不一致的内容；每条给 section/problem/evidence(原文引用)/severity/recommendation。
要求：只报告有原文依据的问题；合并同类小问题；问题按严重程度排序；没有问题就返回空列表，不要为了凑数编造。

文档全文：
{document}"
        );
        let result=self.agents.run(AgentTask::DocumentAudit,project,instruction,feedback).await?;
        let report:crate::domain::AuditReport=serde_json::from_value(result.clone())?;
        let markdown=crate::export::audit::audit_report_markdown(&project.name,&report);
        self.ensure_size(&markdown)?;
        self.repo.save_artifact(&project.id,"audit_report",result,&feedback)?;
        fs::write(project.working_dir()?.join("audit_report.md"),&markdown)?;
        self.repo.update(&project.id,Some("audit_done"),None,Some(None),None,None)?;
        self.repo.event(&project.id,"stage","文档结构审核完成；报告已生成")?;
        Ok(())
    }

    fn save(&self, project: &Project, stage: &str, content: Value, status: &str, feedback: &str) -> Result<()> {
        self.repo.save_artifact(&project.id,stage,content.clone(),feedback)?;
        self.repo.update(&project.id,Some(status),None,Some(None),None,None)?;
        let root=project.working_dir()?;
        if let Some(markdown)=content.get("markdown").and_then(Value::as_str) { fs::write(root.join(format!("{stage}.md")),markdown)?; }
        else { fs::write(root.join(format!("{stage}.json")),serde_json::to_string_pretty(&content)?)?; }
        Ok(())
    }

    fn bounded_document(&self, project: &Project) -> Result<String> {
        let markdown=project.artifact("document").and_then(|v|v.get("markdown")).and_then(Value::as_str).unwrap_or("").to_string();
        if markdown.len()>2*1024*1024 { return Err(AppError::Workflow("正文超过 2 MiB，请先拆分为独立章节项目".into())); }
        Ok(markdown)
    }

    fn ensure_size(&self, markdown: &str) -> Result<()> {
        if markdown.len()>Self::MAX_DOCUMENT_BYTES { return Err(AppError::Workflow("合并后的正文超过 2 MiB，请拆分为独立章节项目".into())); }
        Ok(())
    }

    async fn research(&self, project: &Project, feedback: &str) -> Result<()> {
        let instruction=format!("请针对以下设计目的与参考对象完成有证据的调研。先搜索再抓取重点来源，给出可执行的撰写意见。\n设计目的：{}\n参考对象：{}\n平台：{}\n受众：{}\n最后输出 ResearchReport JSON。来源 ID 必须真实来自工具。",project.purpose,project.reference_text,if project.platform.is_empty(){"未指定"}else{&project.platform},if project.audience.is_empty(){"未指定"}else{&project.audience});
        let result=self.agents.run(AgentTask::Research,project,instruction,feedback).await?;
        self.save(project,"research",result,"research_review",feedback)
    }

    async fn revision_plan(&self, project: &Project, feedback: &str) -> Result<()> {
        let instruction=format!("用户希望修改已完成的策划文档。根据修改目的、范围、约束和当前文档判断影响范围，不要重写文档。research_needed 表示是否必须重新联网调研；列出受影响与可保留章节。\n修改请求：{}\n当前文档：{}",project.artifacts.get("revision_request").unwrap_or(&json!({})),project.artifact("document").unwrap_or(&json!({})));
        let result=self.agents.run(AgentTask::RevisionPlan,project,instruction,feedback).await?;
        self.save(project,"revision_plan",result,"revision_review",feedback)
    }

    async fn framework(&self, project: &Project, feedback: &str) -> Result<()> {
        if !project.approved("research") { return Err(AppError::Workflow("调研意见尚未由用户确认".into())); }
        let instruction=format!("根据用户已确认的调研意见形成可执行 GDD 框架。\n{}\n修改影响计划（如有）：{}\n章节 id 使用稳定英文短横线格式，每章给出 estimated_pages（该章撰写成文的预估页数，正文不含附录，按要求/验收/图示密度宁可高估）。输出 Framework JSON。框架自检清单（输出前逐项确认，任何一条不满足就先修正）：1) 同一机制的规则与数值在多处描述不得自相矛盾；2) 引用的章节/表号/小节必须真实存在；3) 数值上限或保护规则不得与具体动作的无敌帧/霸体等既有设定冲突；4) 互斥条件必须真实成立；5) 每条验收标准可测试、可执行；6) 各章 estimated_pages 之和若超过 30 页，必须显式收敛篇幅，无法收敛时如实给出高估页数，并为每章标注 module 归属——设计目的、核心循环、资源模型、数值总表、术语规范、验收总口径等统领性章节一律标「总纲」，其余按内容内聚聚合成模块并使用完全一致的模块短名（如「武器形态系统」「敌人与Boss系统」），拆分评估将以「总文档-分文档」结构向用户建议；不超过 30 页时 module 留空。",project.artifact("research").unwrap_or(&json!({})),project.artifact("revision_plan").unwrap_or(&json!({})));
        let result=self.agents.run(AgentTask::Framework,project,instruction,feedback).await?;
        // 撰写前拆分评估：单份文档不应超过 30 页；必然超过则生成分卷建议，
        // 在框架确认闸门上展示，由用户决定拆分或知悉后继续。
        let framework:crate::domain::Framework=serde_json::from_value(result.clone())?;
        let plan=crate::domain::SplitPlan::evaluate(&framework.sections);
        self.repo.save_artifact(&project.id,"split_plan",serde_json::to_value(&plan)?,"")?;
        if plan.recommended {
            self.repo.event(&project.id,"gate",&format!("拆分评估：{}",plan.advice))?;
        }
        self.save(project,"framework",result,"framework_review",feedback)
    }

    async fn document(&self, project: &Project, feedback: &str) -> Result<()> {
        if !project.approved("framework") { return Err(AppError::Workflow("文档框架尚未由用户确认".into())); }
        let evidence=self.repo.evidence_list(&project.id,100)?;
        let evidence_json=serde_json::to_string(&evidence)?;
        let evidence_text=crate::paths::truncate_utf8(&evidence_json,45000);
        let old=self.bounded_document(project)?;
        if old.is_empty() {
            let instruction=format!("依据已确认框架撰写完整 GDD，不做提纲式占位。\n{}\n已登记检索证据（优先使用其 URL，引用格式 [标题](URL)）：{}\n关键参考对象至少提供一张真实参考截图，用 image_search 和 select_image；核心循环至少一张自绘流程图。每张图紧邻解释它的正文，写图号、标题与来源。输出 DocumentDraft JSON，markdown 为完整文档。",project.artifact("framework").unwrap_or(&json!({})),evidence_text);
            let result=self.agents.run(AgentTask::Document,project,instruction,feedback).await?;
            return self.save(project,"document",result,"interaction",feedback);
        }
        // Revision of an existing document: patch mode — output only changed
        // sections so output size never scales with document length.
        let headings=extract_headings(&old);
        let empty_request=json!({});
        let revision_request=project.artifacts.get("revision_request").unwrap_or(&empty_request);
        let instruction=format!(
            "这是对既有 GDD 的修订。只输出 DocumentPatches JSON：patches 数组，每项 {{heading, markdown}}。\nheading 必须逐字取自下方章节清单；markdown 为该章节的完整替换内容（以该标题行开头，到下一同级或更高级标题为止）。只输出需要修改的章节，未受影响章节不要出现；确需新增章节时，heading 使用新标题并把补丁插入位置说明写进 markdown 首行注释。\n修改要求：{}\n受影响章节：{}\n章节清单：{}\n现有全文（仅供理解上下文，禁止整篇输出）：{old}",
            serde_json::to_string(project.artifacts.get("revision_request").unwrap_or(&empty_request))?,
            serde_json::to_string(project.artifact("revision_plan").and_then(|plan|plan.get("affected_sections")).unwrap_or(&json!([])))?,
            serde_json::to_string(&headings)?,
        );
        let result=self.agents.run(AgentTask::DocumentPatch,project,instruction,feedback).await?;
        let plan:crate::domain::DocumentPatches=serde_json::from_value(result.clone())?;
        let (merged,warnings)=apply_patches(&old,&plan.patches)?;
        self.ensure_size(&merged)?;
        for warning in warnings { self.repo.event(&project.id,"warning",&warning)?; }
        self.save(project,"document",json!({"markdown":merged}),"interaction",feedback)
    }

    async fn interaction(&self, project: &Project, feedback: &str) -> Result<()> {
        let document=self.bounded_document(project)?;
        let instruction=format!(
            "审阅以下 GDD 全文，撰写「交互设计补充」章节：覆盖交互入口、输入方式与平台差异、界面状态（默认/选中/执行中/成功/失败/不可用/空状态）、操作路径、反馈与防误触；至少为最关键的 1–2 个界面使用 wireframe 生成编号线框图，并在正文中解释每个编号。\n原文较长，切勿在输出中复述或改写原文的任何其他内容——只输出你新增的补充章节。\n只输出 InteractionSupplement JSON：markdown 为该章节的完整 Markdown（以 ## 标题开头）。\n全文如下：\n{document}"
        );
        let result=self.agents.run(AgentTask::InteractionSupplement,project,instruction,feedback).await?;
        let supplement:crate::domain::InteractionSupplement=serde_json::from_value(result.clone())?;
        let merged=replace_supplement(&document,&supplement.markdown);
        self.ensure_size(&merged)?;
        self.save(project,"document",json!({"markdown":merged}),"resources",feedback)?;
        self.repo.save_artifact(&project.id,"interaction",json!({"completed":true}),"")?;
        Ok(())
    }

    async fn resources(&self, project: &Project, feedback: &str) -> Result<()> {
        let document=self.bounded_document(project)?;
        // 长文档一次性穷举资源会顶爆输出上限；按章节分批提取后合并。
        // 单批仍被截断时自适应对半拆分重试，直到每批输出都能装下为止。
        let mut pending:std::collections::VecDeque<String>=split_document_chunks(&document,6000).into_iter().collect();
        let mut merged=crate::domain::ResourcePlan::default();
        let mut batch=0usize;
        while let Some(chunk)=pending.pop_front() {
            batch+=1;
            let chars=chunk.chars().count();
            let instruction=format!(
                "仅针对以下章节片段（约 {chars} 字）提取功能、美术、音效资源，输出 ResourcePlan JSON。\n注意：本文档所描述的玩法机制、规则、数值、AI 行为、输入方案与界面规格本身就是本项目的功能点，必须提取；《巫师3》《黑神话：悟空》等既有游戏才是参考对象，其原版内容不得提取。\n要求：规格与验收标准各一行以内；同一系统多个子项合并为一条资源；宁缺毋滥；\n片段：\n{chunk}"
            );
            self.repo.event(&project.id,"stage",&format!("资源拆解：开始第 {batch} 批提取（约 {chars} 字，剩余 {} 批）",pending.len()))?;
            match self.agents.run(AgentTask::Resources,project,instruction,feedback).await {
                Ok(result)=>{
                    let plan:crate::domain::ResourcePlan=serde_json::from_value(result.clone())?;
                    merged.features.extend(plan.features);
                    merged.art.extend(plan.art);
                    merged.audio.extend(plan.audio);
                    self.repo.event(&project.id,"stage",&format!("资源拆解：完成第 {batch} 批提取（剩余 {} 批）",pending.len()))?;
                },
                Err(AppError::OutputTruncated)=>{
                    match split_chunk_in_half(&chunk) {
                        Some((first,second))=>{
                            pending.push_front(second);
                            pending.push_front(first);
                            batch-=1;
                            self.repo.event(&project.id,"stage","该批内容过密导致输出截断，已对半拆分重试")?;
                        },
                        None=>return Err(AppError::OutputTruncated),
                    }
                },
                Err(error)=>return Err(error),
            }
        }
        dedupe_and_renumber(&mut merged);
        let result=serde_json::to_value(&merged)?;
        let base=document.split("\n## 附录：功能与制作资源拆解").next().unwrap_or(&document);
        self.repo.save_artifact(&project.id,"resources",result,"")?;
        self.save(project,"document",json!({"markdown":format!("{base}{}",resource_markdown(&merged))}),"review",feedback)
    }

    async fn review(&self, project: &Project, feedback: &str) -> Result<()> {
        let document=self.bounded_document(project)?;
        let evidence_json=serde_json::to_string(&self.repo.evidence_list(&project.id,100)?)?;
        let evidence=crate::paths::truncate_utf8(&evidence_json,20000);
        let instruction=format!("独立审核完整 GDD。检查目标一致性、框架覆盖、规则闭环、交互状态、图文引用、来源可追溯与资源清单。只报告有正文证据的问题；若可通过，approved=true 且 findings 为空。输出 Review JSON。\n输出纪律：findings 合并同类问题，最多 15 条，按严重程度排序；每条 problem/recommendation 各不超过 100 字；相同章节多个小问题合并为一条。\n已确认框架：{}\n文档：{}\n证据索引：{}",project.artifact("framework").unwrap_or(&json!({})),document,evidence);
        let acknowledged=project.artifacts.get("review_acknowledged").and_then(Value::as_bool).unwrap_or(false);
        let deferred=project.artifacts.get("deferred_findings").cloned().unwrap_or(json!([]));
        let mut extra=String::from("
owner 归属标准：正文措辞/数值/引用/表格类矛盾归 writer（可在文档内直接修正）；交互规格问题归 interaction；资源清单问题归 producer；调研事实错误归 research；仅当修复必须推翻已确认框架的结构或设计目标时才归 architect。");
        if acknowledged {
            let deferred_list=deferred.as_array().cloned().unwrap_or_default();
            if !deferred_list.is_empty() {
                extra.push_str(&format!("
以下问题已经用户人工知悉暂缓，不要重复报告；仅当正文变更使其不再成立时才需提及：{}",serde_json::to_string(&deferred_list)?));
            }
        }
        let instruction=format!("{instruction}{extra}");
        let result=match self.agents.run(AgentTask::Review,project,instruction.clone(),feedback).await {
            Ok(result)=>result,
            Err(AppError::OutputTruncated)=>{
                self.repo.event(&project.id,"stage","审核发现列表过长被截断；已压缩重试")?;
                let compressed=format!("{instruction}\n\n【输出压缩要求】上次输出被截断。findings 最多 12 条；每条 problem/recommendation 各不超过 80 字；只保留影响可执行性的 high/medium 问题，low 问题合并为一条汇总。");
                self.agents.run(AgentTask::Review,project,compressed,feedback).await?
            },
            Err(error)=>return Err(error),
        };
        let review:crate::domain::Review=serde_json::from_value(result.clone())?;
        if !review.approved && review.findings.is_empty() { return Err(AppError::Workflow("审核拒绝但未给出可修订问题，未自动通过".into())); }
        // 收敛性通过规则：对长文档「零发现才通过」不可达——审核每轮都能
        // 挖出全新中低级问题。当连续修订已被证实有效（本轮无任何上轮
        // 问题重复、无 high 问题、且已完成至少 2 轮修订）时按收敛通过，
        // 剩余中低级问题降级为不阻塞的建议项，全部保留在审核产物中。
        let mut review=review;
        if !review.approved && !review.findings.is_empty() && project.review_round>=2 {
            let has_high=review.findings.iter().any(|f|matches!(f.severity,crate::domain::Severity::High));
            let finding_key=|f:&crate::domain::ReviewFinding| format!("{}|{}",f.section.trim(),f.problem.trim());
            let current:std::collections::HashSet<String>=review.findings.iter().map(|f|finding_key(f)).collect();
            let mut previous_review=serde_json::from_value::<crate::domain::Review>(project.artifact("review").cloned().unwrap_or(json!({}))).unwrap_or_default();
            let repeats=previous_review.findings.iter().filter(|f|current.contains(&finding_key(f))).count();
            if !has_high && repeats==0 {
                self.repo.event(&project.id,"gate","收敛性通过：本轮无高危问题且无上轮重复问题；剩余发现降级为建议项")?;
                review.summary=format!("【按收敛规则通过；以下为不阻塞的建议项】
{}",review.summary);
                review.approved=true;
            }
        }
        let result=serde_json::to_value(&review)?;
        self.save(project,"review",result,"review",feedback)?;
        if review.approved {
            // 同时落上审核产物的 approved 标记：导出门禁读取的是该标记，
            // 此前只改状态导致已通过的项目永远无法导出。
            self.repo.approve(&project.id,"review")?;
            self.repo.update(&project.id,Some("approved"),None,Some(None),None,None)?;
        }
        else if project.review_round>=MAX_REVIEW_ROUNDS { self.repo.update(&project.id,Some("needs_human"),None,Some(Some("自动修订已达 3 轮，审核仍未通过；请人工处理或明确继续。".into())),None,None)?; }
        Ok(())
    }

    async fn revise(&self, project: &Project, feedback: &str) -> Result<()> {
        let review:crate::domain::Review=serde_json::from_value(project.artifact("review").cloned().unwrap_or(json!({})))?;
        if review.approved { return Err(AppError::Workflow("审核已通过，不需要自动修订".into())); }
        let acknowledged=project.artifacts.get("review_acknowledged").and_then(Value::as_bool).unwrap_or(false);
        let extra_authorized=project.artifacts.get("extra_round_authorized").and_then(Value::as_bool).unwrap_or(false);
        // 三轮上限后的两条人工出口：知悉架构类问题，或明确授权追加一轮；
        // 每次授权只消费一轮，用完即回到上限。
        if !acknowledged && !extra_authorized && project.review_round>=MAX_REVIEW_ROUNDS {
            return Err(AppError::Workflow("自动修订已达 3 轮；请人工修改正文、调整框架，或在页面上明确授权追加一轮修订".into()));
        }
        let architecture_findings=review.findings.iter().any(|f|matches!(f.owner,Role::Research|Role::Architect));
        if architecture_findings && !acknowledged {
            return Err(AppError::Workflow("问题涉及调研或架构，请人工调整已确认意见/框架；若决定带病继续，可点击「架构类问题已人工知悉」跳过此类问题修订其余项".into()));
        }
        if acknowledged {
            let processable=review.findings.iter().any(|f|matches!(f.owner,Role::Writer|Role::Interaction|Role::Producer));
            if !processable { return Err(AppError::Workflow("本轮剩余问题均为架构/调研类新问题，需人工决策；请调整框架或修改正文后重试".into())); }
        }
        let original_document=self.bounded_document(project)?;
        let mut document=original_document.clone();
        for role in [Role::Writer,Role::Interaction,Role::Producer] {
            let findings:Vec<_>=review.findings.iter().filter(|finding|finding.owner==role).collect();
            if findings.is_empty() { continue; }
            let findings_json=serde_json::to_string(&findings)?;
            if role==Role::Producer {
                let instruction=format!("依据正文和以下审核问题更新资源清单，输出 ResourcePlan JSON。\n问题：{findings_json}\n正文：{document}");
                let result=self.agents.run(AgentTask::Resources,project,instruction,feedback).await?;
                let plan:crate::domain::ResourcePlan=serde_json::from_value(result.clone())?;
                self.repo.save_artifact(&project.id,"resources",result,"")?;
                document=format!("{}{}",document.split("\n## 附录：功能与制作资源拆解").next().unwrap_or(&document),resource_markdown(&plan));
            } else if role==Role::Writer {
                // Patch mode: only output replaced sections, never the whole document.
                let headings=extract_headings(&document);
                let hotspot_sections:Vec<String>=findings.iter().map(|finding|finding.section.split_whitespace().next().unwrap_or(finding.section.as_str()).to_string()).collect();
                let instruction=format!(
                    "仅修复以下审核问题。只输出 DocumentPatches JSON：patches 数组，每项 {{heading, markdown}}；heading 逐字取自下方章节清单，markdown 为该章节完整替换内容。未受影响章节不要输出。清单中没有对应章节时，把修改内容并入清单中最相关章节的补丁，不要发明新标题。\n数值自查纪律（强制）：修改任何数值、公式、消耗或收益定义后，必须重读所在章节全部相关数值并保证相互自洽；不得引入未定义的量、区间或基准；热点章节（{hotspot_sections:?}）必须整段通读自查后再输出补丁，不允许只改被点名的那一句。\n问题：{findings_json}\n章节清单：{}\n现有全文：{document}",
                    serde_json::to_string(&headings)?
                );
                let result=self.agents.run(AgentTask::DocumentPatch,project,instruction,feedback).await?;
                let plan:crate::domain::DocumentPatches=serde_json::from_value(result.clone())?;
                let (patched,warnings)=apply_patches(&document,&plan.patches)?;
                document=patched;
                for warning in warnings { self.repo.event(&project.id,"warning",&warning)?; }
            } else {
                let instruction=format!(
                    "仅修复以下审核问题，输出 InteractionSupplement JSON：markdown 为更新后的交互补充章节完整 Markdown（## 开头），不要复述原文。\n问题：{findings_json}\n现有全文：{document}"
                );
                let result=self.agents.run(AgentTask::InteractionSupplement,project,instruction,feedback).await?;
                let supplement:crate::domain::InteractionSupplement=serde_json::from_value(result.clone())?;
                document=replace_supplement(&document,&supplement.markdown);
            }
            self.ensure_size(&document)?;
        }
        // 防呆：修订后正文一个字没变，复审必然复现同样的问题——
        // 直接失败并说明原因，不浪费一轮审核调用。
        if document==original_document {
            return Err(AppError::Workflow("修订未产生任何正文变化（模型返回了空补丁或未生效补丁），已跳过复审；请重试修订或人工修改正文".into()));
        }
        self.repo.save_artifact(&project.id,"document",json!({"markdown":document}),"")?;
        fs::write(project.working_dir()?.join("document.md"),&document)?;
        let mut artifacts=self.repo.require(&project.id)?.artifacts;
        artifacts["extra_round_authorized"]=json!(false);
        self.repo.update(&project.id,None,Some(artifacts),None,None,Some(project.review_round+1))?;
        self.review(&self.repo.require(&project.id)?,feedback).await
    }

    pub async fn feedback(&self, project_id: &str, stage: &str, request: &GateRequest) -> Result<Project> {
        let project=self.repo.require(project_id)?;
        let expected=match stage { "research"=>"research_review","framework"=>"framework_review","revision_plan"=>"revision_review",_=>return Err(AppError::Workflow("该阶段不支持反馈修改".into())) };
        if project.status!=expected { return Err(AppError::Workflow("当前状态不接受此阶段反馈".into())); }
        if let Some(content)=&request.content {
            let value:Value=serde_json::from_str(content).map_err(|error|AppError::Invalid(format!("JSON 格式错误：{error}")))?;
            self.save(&project,stage,value,expected,&request.feedback)?;
            return self.repo.require(project_id);
        }
        self.execute(project_id,stage,&request.feedback).await
    }

    pub fn approve(&self, project_id: &str, stage: &str) -> Result<String> {
        let project=self.repo.require(project_id)?;
        let expected=match stage { "research"=>"research_review","framework"=>"framework_review","revision_plan"=>"revision_review",_=>return Err(AppError::Workflow("当前阶段不可确认或前置条件尚未满足".into())) };
        if project.status!=expected { return Err(AppError::Workflow("当前阶段不可确认或前置条件尚未满足".into())); }
        self.repo.approve(project_id,stage)?;
        self.repo.event(project_id,"gate",&format!("用户确认 {stage}"))?;
        let next=match stage {
            "research"=>"framework",
            "framework"=>"document",
            "revision_plan"=>if project.artifact("revision_plan").and_then(|v|v.get("research_needed")).and_then(Value::as_bool).unwrap_or(false) { "research" } else { "framework" },
            _=>return Err(AppError::Workflow("未知阶段".into())),
        };
        if stage=="revision_plan" && next=="framework" { self.repo.approve(project_id,"research")?; }
        self.repo.update(project_id,Some(if next=="document"{"framework_approved"}else{"interrupted"}),None,Some(None),None,None)?;
        Ok(next.into())
    }

    /// 三轮上限后的「明确继续」：用户每次点击授权且仅授权一轮追加修订。
    /// 删除项目：数据库全部记录、按项目散键（会话/全自动开关）与整个工作目录。
    /// 父项目会级联删除其全部子文档项目；运行中的项目（含子项目）不可删；
    /// 工作目录必须位于输出根下、是其直接子目录且以项目 id 前 8 位结尾，
    /// 任何形态异常都拒绝删除以保护数据。
    pub fn delete_project(&self, project_id: &str) -> Result<usize> {
        let ids=self.repo.descendant_ids(project_id)?;
        for id in &ids {
            let project=self.repo.require(id)?;
            if project.running() { return Err(AppError::Workflow(format!("「{}」任务运行中，请先等待完成或取消后再删除",project.name))); }
        }
        for id in &ids { self.delete_one(id)?; }
        Ok(ids.len())
    }

    fn delete_one(&self, project_id: &str) -> Result<()> {
        let project=self.repo.require(project_id)?;
        let output=self.config.output_dir.canonicalize().unwrap_or_else(|_|self.config.output_dir.clone());
        let suffix=format!("-{}",project.id.get(..8).unwrap_or(""));
        let removal:Option<Result<Option<std::path::PathBuf>>>=project.artifacts.get("working_dir").and_then(Value::as_str).map(|root|{
            // 统一 canonicalize：Windows 下扩展路径前缀（\\?\）会让原始拼接与规范化结果恒不相等。
            let Ok(canonical)=std::path::PathBuf::from(root).canonicalize() else { return Ok(None); };
            let parent_ok=canonical.parent().map(|parent|parent==output).unwrap_or(false);
            let name_ok=canonical.file_name().map(|name|name.to_string_lossy().ends_with(&suffix)).unwrap_or(false);
            if parent_ok && name_ok { Ok(Some(canonical)) } else { Err(AppError::Invalid("工作目录位置异常或与项目不匹配，已拒绝删除以保护数据".into())) }
        });
        if let Some(result)=removal {
            // 目录不存在或项目残缺无 working_dir：仅清数据库。
            if let Some(path)=result? { fs::remove_dir_all(path)?; }
        }
        self.repo.delete_project(project_id)?;
        Ok(())
    }

    /// 拆分评估建议「总文档-分文档」结构时，一键按建议创建子文档项目（各自走五角色流水线）。
    pub fn split_project(&self, project_id: &str) -> Result<Vec<Project>> {
        let project=self.repo.require(project_id)?;
        if project.running() { return Err(AppError::Workflow("任务运行时不能拆分".into())); }
        if project.artifacts.get("project_type").and_then(Value::as_str)==Some("document_review") {
            return Err(AppError::Workflow("审核类项目无需拆分".into()));
        }
        let framework:crate::domain::Framework=serde_json::from_value(project.artifact("framework").cloned().ok_or_else(||AppError::Workflow("尚无框架产物，先完成调研与框架生成".into()))?)?;
        let plan:crate::domain::SplitPlan=serde_json::from_value(project.artifact("split_plan").cloned().ok_or_else(||AppError::Workflow("尚无拆分评估产物".into()))?)?;
        if !plan.recommended || plan.parts.is_empty() { return Err(AppError::Workflow("拆分评估未建议拆分，无需创建分卷".into())); }
        let mut created=Vec::new();
        for part in &plan.parts {
            let sections:Vec<&crate::domain::FrameworkSection>=framework.sections.iter().filter(|s|part.section_ids.contains(&s.id)).collect();
            let mut purpose=if part.role=="master" {
                format!("《{}》总纲（总文档）：统领各分文档的核心约定——数值总表、术语、验收总口径以本文为准，各分文档引用本文口径、不得私自另立数值。本卷章节：",project.name)
            } else {
                format!("《{}》{}（分文档 · 模块「{}」）：本分文档按模块「{}」撰写，数值与术语一律引用总纲口径，与总纲及其他分文档协调引用关系。本卷章节：",project.name,part.name,part.module,part.module)
            };
            for section in &sections {
                purpose.push_str(&format!("\n【{}】{}",section.title,section.purpose));
                for requirement in &section.requirements { purpose.push_str(&format!("\n- 要求：{requirement}")); }
                for acceptance in &section.acceptance { purpose.push_str(&format!("\n- 验收：{acceptance}")); }
            }
            purpose=crate::paths::truncate_utf8(&purpose,11000).to_string();
            let data=crate::domain::ProjectCreate{
                name:crate::paths::truncate_utf8(&format!("{}·{}",project.name,part.name),90).to_string(),
                purpose, references:project.reference_text.clone(),
                platform:project.platform.clone(), audience:project.audience.clone(),
            };
            created.push(self.create(&data)?);
        }
        // 子文档项目挂到父项目下：首页不单独展示，随父项目统一管理。
        for child in &created { self.repo.set_parent(&child.id,Some(&project.id))?; }
        let mut artifacts=project.artifacts.clone();
        artifacts["split_executed"]=json!(created.iter().map(|p|json!({"id":p.id,"name":p.name})).collect::<Vec<_>>());
        self.repo.update(project_id,None,Some(artifacts),None,None,None)?;
        self.repo.event(project_id,"gate",&format!("已按拆分建议创建 {} 个子文档项目（总文档-分文档结构）；父项目可改写为总纲或删除",created.len()))?;
        Ok(created)
    }

    /// 用户知悉拆分建议后仍按单文档撰写：记录知悉标记，框架闸门恢复可确认。
    pub fn acknowledge_split(&self, project_id: &str) -> Result<()> {
        let project=self.repo.require(project_id)?;
        if project.running() { return Err(AppError::Workflow("任务运行时不能修改知悉状态".into())); }
        let mut artifacts=project.artifacts;
        artifacts["split_acknowledged"]=json!(true);
        self.repo.update(project_id,None,Some(artifacts),None,None,None)?;
        self.repo.event(project_id,"gate","用户知悉拆分建议，选择按单文档继续撰写")?;
        Ok(())
    }

    pub fn authorize_extra_round(&self, project_id: &str) -> Result<()> {
        let project=self.repo.require(project_id)?;
        if project.running() { return Err(AppError::Workflow("任务运行时不能授权".into())); }
        if !matches!(project.status.as_str(),"needs_human"|"interrupted") { return Err(AppError::Workflow("当前状态无需人工授权".into())); }
        let review:crate::domain::Review=serde_json::from_value(project.artifact("review").cloned().ok_or_else(||AppError::Workflow("尚无审核产物".into()))?)?;
        if review.approved { return Err(AppError::Workflow("审核已通过".into())); }
        if project.review_round<MAX_REVIEW_ROUNDS { return Err(AppError::Workflow("尚未达到三轮上限，无需人工授权".into())); }
        let mut artifacts=project.artifacts;
        artifacts["extra_round_authorized"]=json!(true);
        self.repo.update(project_id,Some("review"),Some(artifacts),Some(None),None,None)?;
        self.repo.event(project_id,"gate","用户明确授权追加一轮自动修订")?;
        Ok(())
    }

    pub fn start_revision(&self, project_id: &str, request: &RevisionRequest) -> Result<()> {
        let project=self.repo.require(project_id)?;
        if project.running() { return Err(AppError::Workflow("任务运行时不能发起修改".into())); }
        if project.artifacts.get("project_type").and_then(Value::as_str)==Some("document_review") {
            return Err(AppError::Workflow("审核文档项目不支持五角色修订流程；请在文档预览中修改原文后重新结构审核".into()));
        }
        if project.artifact("document").is_none() { return Err(AppError::Workflow("尚无可修改的正文".into())); }
        let mut artifacts=project.artifacts.clone();
        artifacts["revision_request"]=serde_json::to_value(request)?;
        artifacts["base_document"]=project.artifact("document").cloned().unwrap_or_else(||json!({}));
        for stage in ["research","framework","document","interaction","resources","review","revision_plan"] {
            if let Some(artifact)=artifacts.get_mut(stage) { artifact["approved"]=json!(false); }
        }
        artifacts["review_acknowledged"]=json!(false);
        artifacts["deferred_findings"]=json!([]);
        self.repo.update(project_id,Some("revision_planning"),Some(artifacts),Some(None),Some(project.revision+1),Some(0))?;
        self.repo.save_artifact(project_id,"revision_request",serde_json::to_value(request)?,"")?;
        Ok(())
    }

    pub fn manual_document(&self, project_id: &str, content: &str) -> Result<()> {
        let project=self.repo.require(project_id)?;
        if project.running() { return Err(AppError::Workflow("任务运行时不能手动编辑".into())); }
        if content.trim().is_empty() { return Err(AppError::Workflow("文档不能为空".into())); }
        if content.len()>2*1024*1024 { return Err(AppError::Workflow("正文超过 2 MiB，请先拆分".into())); }
        let audit_type=project.artifacts.get("project_type").and_then(Value::as_str)==Some("document_review");
        let next_status=if audit_type {"audit_ready"} else if project.artifact("document").is_some(){"resources"}else{&project.status};
        self.save(&project,"document",json!({"markdown":content}),next_status,"")?;
        if audit_type { self.repo.event(project_id,"edit","导入文档已修改；可重新进行结构审核")?; }
        else { self.repo.event(project_id,"edit","用户手动保存正文；需重新整理资源并审核")?; }
        Ok(())
    }
}

/// 章节标题清单（1–4 级），供补丁模型逐字引用。
fn extract_headings(markdown: &str) -> Vec<String> {
    markdown.lines().filter_map(|line| {
        let trimmed=line.trim();
        if !trimmed.starts_with('#') { return None; }
        let hashes=trimmed.chars().take_while(|&c|c=='#').count();
        if hashes>4 { return None; }
        let title=trimmed[hashes..].trim();
        if title.is_empty() { return None; }
        Some(title.to_string())
    }).collect()
}

/// 在正文中定位章节标题：返回（标题行起点，内容起点，标题级别）。
fn find_section(markdown: &str, heading: &str) -> Option<(usize,usize,usize)> {
    let target=heading.trim();
    let mut offset=0;
    for line in markdown.split_inclusive('\n') {
        let trimmed=line.trim_end();
        if trimmed.starts_with('#') {
            let hashes=trimmed.chars().take_while(|&c|c=='#').count();
            let title=trimmed[hashes..].trim();
            if title==target { return Some((offset,offset+line.len(),hashes)); }
        }
        offset+=line.len();
    }
    None
}

/// 从内容起点向后扫描，返回第一个同级或更高级标题的起点；无则到文末。
fn section_end(markdown: &str, scan_from: usize, level: usize) -> usize {
    let mut offset=scan_from;
    for line in markdown[scan_from..].split_inclusive('\n') {
        let trimmed=line.trim_end();
        if trimmed.starts_with('#') {
            let hashes=trimmed.chars().take_while(|&c|c=='#').count();
            if hashes<=level { return offset; }
        }
        offset+=line.len();
    }
    markdown.len()
}

/// 把交互补充章节合并进正文：优先插入到资源附录之前，否则追加到文末。
fn merge_supplement(document: &str, supplement: &str) -> String {
    let supplement=supplement.trim();
    if document.starts_with("## 附录：功能与制作资源拆解") { return format!("{supplement}

{document}"); }
    if let Some(idx)=document.find("\n## 附录：功能与制作资源拆解") {
        format!("{}\n\n{}\n{}", &document[..idx], supplement, &document[idx+1..])
    } else {
        format!("{}\n\n{}", document.trim_end(), supplement)
    }
}

/// 修订交互补充：若正文已存在同名补充章节则整段替换，否则按合并规则插入。
fn replace_supplement(document: &str, supplement: &str) -> String {
    let title=supplement.trim().lines().find_map(|line| {
        let trimmed=line.trim();
        trimmed.strip_prefix("## ").map(str::trim)
    });
    if let Some(title)=title {
        if let Some((start,_,level))=find_section(document,title) {
            let heading_line_len=document[start..].find('\n').map(|i|i+1).unwrap_or(document.len()-start);
            let end=section_end(document,start+heading_line_len,level);
            let mut out=String::with_capacity(document.len()+supplement.len());
            out.push_str(&document[..start]);
            out.push_str(supplement.trim());
            out.push('\n');
            out.push_str(&document[end..]);
            return out;
        }
    }
    merge_supplement(document,supplement)
}

/// 按二级章节把正文切成片段（前言并入第一批），再贪心合并至不超过 max_chars。
fn split_document_chunks(document: &str, max_chars: usize) -> Vec<String> {
    let mut sections:Vec<String>=Vec::new();
    for line in document.split_inclusive('\n') {
        if sections.is_empty() || line.starts_with("## ") {
            sections.push(line.to_string());
        } else if let Some(last)=sections.last_mut() {
            last.push_str(line);
        }
    }
    if sections.is_empty() { sections.push(document.to_string()); }
    let mut chunks:Vec<String>=Vec::new();
    for section in &sections {
        match chunks.last_mut() {
            Some(last) if last.chars().count()+section.chars().count()<=max_chars => last.push_str(section),
            _=>chunks.push(section.clone()),
        }
    }
    if chunks.is_empty() { chunks.push(document.to_string()); }
    chunks
}

/// 把被截断的批次沿最近的 ###/#### 边界对半拆开；过短或无法拆分时放弃。
fn split_chunk_in_half(chunk: &str) -> Option<(String,String)> {
    if chunk.len()<800 { return None; }
    let mid=chunk.len()/2;
    let mut boundary=None;
    let mut best_distance=usize::MAX;
    let candidates=chunk.match_indices("\n### ").chain(chunk.match_indices("\n#### ")).map(|(index,_)|index);
    for index in candidates {
        let distance=index.abs_diff(mid);
        if distance<best_distance && index>200 && chunk.len()-index>200 {
            best_distance=distance; boundary=Some(index+1);
        }
    }
    if boundary.is_none() {
        for index in chunk.match_indices("\n\n").map(|(index,_)|index) {
            let distance=index.abs_diff(mid);
            if distance<best_distance && index>200 && chunk.len()-index>200 {
                best_distance=distance; boundary=Some(index+2);
            }
        }
    }
    let index=boundary?;
    Some((chunk[..index].to_string(),chunk[index..].to_string()))
}

/// 合并各批提取结果：按（名称+来源章节）去重，再按类别重新编号保证 ID 唯一。
fn dedupe_and_renumber(plan: &mut crate::domain::ResourcePlan) {
    // ID 稳定策略：同名资源沿用上一版 ID（资源名是跨版本自然键）；
    // 仅对真正新增的资源分配未占用新 ID。此前每轮全部重编 F-001…F-N，
    // 正文里上一版写入的 F-xxx 引用立刻全部失效，审核→修订→重拆解因此
    // 永远无法收敛（实测 12 轮反复出现引用错配类发现）。
    fn dedupe(items: Vec<crate::domain::ResourceItem>, prefix: &str, next_serial: &mut u16) -> Vec<crate::domain::ResourceItem> {
        let mut seen_names=std::collections::HashSet::new();
        let mut result=Vec::new();
        for item in items {
            let key=(item.name.trim().to_string(),item.source_section.trim().to_string());
            if !seen_names.insert(key) { continue; }
            result.push(item);
        }
        let mut used:std::collections::HashSet<String>=Default::default();
        for item in result.iter_mut() {
            let id=item.id.trim().to_string();
            if id.is_empty() || !used.insert(id.clone()) {
                // 跨批次模型会给不同功能分配同一 ID：冲突者一律改派新 ID
                item.id=String::new();
            }
        }
        for item in result.iter_mut() {
            if item.id.trim().is_empty() {
                loop {
                    *next_serial+=1;
                    let candidate=format!("{prefix}-{next_serial:03}");
                    if used.insert(candidate.clone()) { item.id=candidate; break; }
                }
            }
        }
        result
    }
    let mut f_serial=0; let mut a_serial=0; let mut s_serial=0;
    plan.features=dedupe(std::mem::take(&mut plan.features),"F",&mut f_serial);
    plan.art=dedupe(std::mem::take(&mut plan.art),"A",&mut a_serial);
    plan.audio=dedupe(std::mem::take(&mut plan.audio),"S",&mut s_serial);
}

/// 应用章节补丁：精确/模糊定位章节并整段替换；
/// 确实无对应章节的补丁作为新增内容插入附录前并返回警告，内容绝不丢失。
fn apply_patches(document: &str, patches: &[crate::domain::DocumentPatch]) -> Result<(String,Vec<String>)> {
    if patches.is_empty() { return Err(AppError::Workflow("模型未返回任何章节补丁".into())); }
    let mut md=document.to_string();
    let mut warnings=Vec::new();
    for patch in patches {
        let heading=patch.heading.trim();
        if heading.is_empty() { return Err(AppError::Workflow("补丁缺少章节标题".into())); }
        if let Some((start,content_start,level))=find_section_fuzzy(&md,heading) {
            let end=section_end(&md,content_start,level);
            let mut replacement=patch.markdown.trim().to_string();
            replacement.push('\n');
            md.replace_range(start..end,&replacement);
        } else {
            warnings.push(format!("未在正文中找到章节「{}」，该补丁已作为新增内容插入附录前，请人工核对位置",heading));
            md=merge_supplement(&md,&patch.markdown);
        }
    }
    Ok((md,warnings))
}

fn normalized_heading(heading: &str) -> String {
    heading.chars().filter(|c|!c.is_whitespace()).collect::<String>().to_lowercase()
}

/// 先逐字匹配，再按归一化标题双向包含匹配（模型常缩写或改写标题）。
fn find_section_fuzzy(markdown: &str, heading: &str) -> Option<(usize,usize,usize)> {
    if let Some(hit)=find_section(markdown,heading) { return Some(hit); }
    let needle=normalized_heading(heading);
    if needle.is_empty() { return None; }
    let mut offset=0;
    for line in markdown.split_inclusive('\n') {
        let trimmed=line.trim_end();
        if trimmed.starts_with('#') {
            let hashes=trimmed.chars().take_while(|&c|c=='#').count();
            let title=trimmed[hashes..].trim();
            let hay=normalized_heading(title);
            if !hay.is_empty() && (hay.contains(&needle)||needle.contains(&hay)) {
                return Some((offset,offset+line.len(),hashes));
            }
        }
        offset+=line.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_replace_targeted_sections_only() {
        let doc="# T\n\n## A\n\nold a\n\n### A1\n\ndeep\n\n## B\n\nold b\n";
        let patches=vec![crate::domain::DocumentPatch{heading:"A".into(),markdown:"## A\n\nnew a\n".into()}];
        let (out,_w)=apply_patches(doc,&patches).unwrap();
        assert!(out.contains("new a") && out.contains("old b") && out.contains("## B"));
        assert!(!out.contains("old a") && !out.contains("deep"));
        assert!(apply_patches(doc,&[]).is_err());
    }

    #[test]
    fn unknown_patch_heading_inserts_as_new_content() {
        let doc="# T\n\n## A\n\nold\n\n## 附录：功能与制作资源拆解\n\nrows\n";
        let patches=vec![crate::domain::DocumentPatch{heading:"不存在的章节".into(),markdown:"## 新增修正\n\n补丁内容".into()}];
        let (out,warnings)=apply_patches(doc,&patches).unwrap();
        assert_eq!(warnings.len(),1);
        assert!(out.contains("补丁内容"));
        assert!(out.find("补丁内容").unwrap()<out.find("附录").unwrap());
    }

    #[test]
    fn degenerate_empty_heading_never_fuzzy_matches() {
        // 文档里出现孤立的 "##" 行时，归一化标题为空串；
        // 空串包含匹配会让任意补丁命中该行并吞掉整段文档。
        let doc="# T

##

正文A

## B

正文B
";
        assert!(find_section_fuzzy(doc,"完全无关的补丁标题").is_none());
        // 正常标题仍可模糊定位
        assert!(find_section_fuzzy(doc,"B").is_some());
    }

    #[test]
    fn fuzzy_heading_match_tolerates_renamed_titles() {
        let doc="# T\n\n## 9.1 主机手柄映射（可改建）\n\n正文\n";
        let patches=vec![crate::domain::DocumentPatch{heading:"5.1 输入映射".into(),markdown:"## 5.1 输入映射\n\n新映射规则".into()}];
        let (out,warnings)=apply_patches(doc,&patches).unwrap();
        // 模型臆造的标题无法匹配：回退为附录前插入，内容不丢失，原章节不被误改
        assert_eq!(warnings.len(),1);
        assert!(out.contains("正文"));
        let patches2=vec![crate::domain::DocumentPatch{heading:"9.1 主机手柄映射".into(),markdown:"## 9.1 主机手柄映射（可改建）\n\n更新后的映射".into()}];
        let (out2,w2)=apply_patches(&out,&patches2).unwrap();
        assert_eq!(w2.len(),0);
        assert!(out2.contains("更新后的映射"));
    }

    #[test]
    fn supplement_inserts_before_appendix() {
        let doc="# T\n\nbody\n\n## 附录：功能与制作资源拆解\n\n| x |\n";
        let out=merge_supplement(doc,"## 交互设计补充\n\nwireframe");
        assert!(out.find("交互设计补充").unwrap()<out.find("附录：功能").unwrap());
        assert!(out.ends_with("| x |\n"));
    }

    #[test]
    fn replace_supplement_updates_existing_block() {
        let doc="# T\n\n## 交互设计补充\n\nold ix\n\n## 附录\n\nrows\n";
        let out=replace_supplement(doc,"## 交互设计补充\n\nnew ix");
        assert!(out.contains("new ix") && !out.contains("old ix") && out.contains("rows"));
    }

    #[test]
    fn heading_extraction_and_section_bounds() {
        let heads=extract_headings("# T\n## A\n### A1\n#### deep\n");
        assert_eq!(heads,vec!["T","A","A1","deep"]);
        let doc="# T\n\n## A\n\na\n\n### A1\n\ndeep\n\n## B\n\nb\n";
        let (_,content_start,level)=find_section(doc,"A").unwrap();
        assert_eq!(section_end(doc,content_start,level),doc.find("## B").unwrap());
    }

    #[test]
    fn chunking_groups_small_sections_and_respects_limit() {
        let doc="# 标题\n\n前言。\n\n## 一\n\n内容一。\n\n## 二\n\n内容二。\n\n## 三\n\n内容三比较长一些。\n";
        let chunks=split_document_chunks(doc,40);
        assert!(chunks.len()>=2);
        let joined=chunks.join("");
        for key in ["前言。","内容一。","内容二。","内容三比较长一些。"] {
            assert!(joined.contains(key),"chunking lost content: {key}");
        }
        for chunk in &chunks {
            assert!(chunk.chars().count()<=60,"chunk too large: {}",chunk.chars().count());
        }
        assert_eq!(split_document_chunks("short",6000).len(),1);
    }

    #[test]
    fn split_chunk_in_half_finds_nearest_subsection_boundary() {
        let filler="填充内容以超过最小拆分长度。".repeat(30);
        let doc=format!("# T\n\n## 一\n\n{filler}\n\n### 一甲\n\n{filler}\n\n## 二\n\n{filler}\n\n### 二甲\n\n{filler}\n");
        let (first,second)=split_chunk_in_half(&doc).unwrap();
        assert!(first.contains("一甲") || first.contains("## 一"));
        assert!(second.contains("二甲") || second.contains("## 二"));
        assert_eq!(format!("{first}{second}"),doc);
        // 过短内容直接放弃，交由上层报错
        assert!(split_chunk_in_half("短文本").is_none());
    }

    #[test]
    fn dedupe_renames_and_keeps_first() {
        use crate::domain::{ResourceItem,ResourcePlan};
        let item=|id:&str,name:&str,section:&str| ResourceItem{id:id.into(),name:name.into(),specification:"s".into(),source_section:section.into(),dependencies:"".into(),priority:crate::domain::Priority::P1,acceptance:"a".into()};
        let mut plan=ResourcePlan{
            features:vec![item("F-007","采集","核心循环"),item("F-002","采集","核心循环"),item("","制作","核心循环")],
            art:vec![item("A-009","采集界面","交互")],
            audio:vec![],
        };
        dedupe_and_renumber(&mut plan);
        // 同名沿用已有 ID，新增项获得未占用 ID，绝不整体重编
        assert_eq!(plan.features.iter().map(|i|i.id.as_str()).collect::<Vec<_>>(),vec!["F-007","F-001"]);
        assert_eq!(plan.art[0].id,"A-009");
    }
}
