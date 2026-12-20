use std::sync::Arc;
use async_trait::async_trait;
use gdd_harness::{agent::runtime::{AgentExecutor, AgentTask}, config::Config, domain::{Annotation, Project, Role}, repository::Repository, workflow::Workflow};
use serde_json::{json, Value};

/// 框架章节可配置预估页数的模拟 Agent。
struct SizedFramework { pages: f32 }
#[async_trait]
impl AgentExecutor for SizedFramework {
    async fn run(&self, task: AgentTask, _project: &Project, _instruction: String, _feedback: &str) -> gdd_harness::Result<Value> {
        Ok(match task {
            AgentTask::Framework=>json!({
                "title":"大文档","summary":"含 10 章的框架",
                "sections":(1..=10).map(|i|json!({
                    "id":format!("sec{i}"),"title":format!("第{i}章 系统规则"),"purpose":"规则",
                    "requirements":[format!("要求甲{i}"),format!("要求乙{i}")],
                    "visuals":[],"acceptance":[format!("验收{i}")],
                    "estimated_pages":self.pages
                })).collect::<Vec<_>>()
            }),
            AgentTask::Research|AgentTask::DocumentAudit|AgentTask::RevisionPlan|AgentTask::Review|AgentTask::Document|AgentTask::DocumentPatch|AgentTask::InteractionSupplement=>json!({"summary":"无"}),
            AgentTask::Resources=>json!({"features":[],"art":[],"audio":[]}),
        })
    }
    async fn annotate(&self, _project: &Project, _path: &str, _title: &str) -> gdd_harness::Result<Vec<Annotation>> { Ok(vec![]) }
}

async fn setup(repo:&Repository,workflow:&Workflow) -> String {
    let project=workflow.create(&gdd_harness::domain::ProjectCreate{name:"拆分测试".into(),purpose:"目的".into(),references:"参考".into(),platform:"".into(),audience:"".into()}).unwrap();
    workflow.execute(&project.id,"research","").await.unwrap();
    workflow.approve(&project.id,"research").unwrap();
    let _=repo;
    project.id
}

/// 零条目章节的极简框架（密度下限 = 2 页/章）。
struct LeanFramework;
#[async_trait]
impl AgentExecutor for LeanFramework {
    async fn run(&self, task: AgentTask, _project: &Project, _instruction: String, _feedback: &str) -> gdd_harness::Result<Value> {
        Ok(match task {
            AgentTask::Framework=>json!({
                "title":"小文档","summary":"含 10 章的轻量框架",
                "sections":(1..=10).map(|i|json!({
                    "id":format!("sec{i}"),"title":format!("第{i}章"),"purpose":"规则",
                    "requirements":[],"visuals":[],"acceptance":[],"estimated_pages":2.0
                })).collect::<Vec<_>>()
            }),
            AgentTask::Research=>json!({"summary":"无"}),
            _=>json!({"summary":"无"}),
        })
    }
    async fn annotate(&self, _project: &Project, _path: &str, _title: &str) -> gdd_harness::Result<Vec<Annotation>> { Ok(vec![]) }
}

#[tokio::test]
async fn oversized_framework_produces_balanced_split_plan() {
    let dir=tempfile::tempdir().unwrap();
    let config=Config::with_dirs(env!("CARGO_MANIFEST_DIR"),dir.path(),dir.path().join("outputs"),8766);
    config.init().unwrap();
    let repo=Repository::new(dir.path().join("test.db")).unwrap();
    let workflow=Workflow::new(repo.clone(),Arc::new(SizedFramework{pages:9.0}),config);
    let id=setup(&repo,&workflow).await;
    workflow.execute(&id,"framework","").await.unwrap();
    let project=repo.require(&id).unwrap();
    assert_eq!(project.status,"framework_review");
    let plan:serde_json::Value=project.artifact("split_plan").unwrap().clone();
    assert_eq!(plan["recommended"],json!(true),"10 章 × 9 页 = 90 页必须触发拆分建议");
    assert_eq!(plan["estimated_total_pages"],json!(90.0));
    let parts=plan["parts"].as_array().unwrap();
    assert!(parts.len()>=2 && parts.len()<=6,"建议卷数在 2–6：{}",parts.len());
    // 每卷页数尽量均衡且接近上限但不超过太多
    let pages:Vec<f32>=parts.iter().map(|p|p["estimated_pages"].as_f64().unwrap() as f32).collect();
    let spread=pages.iter().fold(f32::MIN,|a,&b|a.max(b))-pages.iter().fold(f32::MAX,|a,&b|a.min(b));
    assert!(spread<=30.0,"各卷页数差不应过大：{pages:?}");
    assert_eq!(pages.iter().map(|p|*p as i32).sum::<i32>(),90,"分卷页数之和等于总页数");
    // 每卷的章节 id 拼起来覆盖全部章节
    let mut ids:Vec<String>=parts.iter().flat_map(|p|p["section_ids"].as_array().unwrap().iter().map(|v|v.as_str().unwrap().to_string())).collect();
    ids.sort();
    let mut expected:Vec<String>=(1..=10).map(|i|format!("sec{i}")).collect();
    expected.sort();
    assert_eq!(ids,expected,"分卷必须覆盖全部章节且不重复");
    assert!(repo.events(&id).unwrap().iter().any(|e|e["message"].as_str().map(|m|m.contains("拆分评估")).unwrap_or(false)));
}

#[tokio::test]
async fn undersized_framework_advises_single_document() {
    // 章节无条目时密度下限 = 2.0，模型估 2.0 → max 相同，10 章 20 页不触发拆分。
    let dir=tempfile::tempdir().unwrap();
    let config=Config::with_dirs(env!("CARGO_MANIFEST_DIR"),dir.path(),dir.path().join("outputs"),8766);
    config.init().unwrap();
    let repo=Repository::new(dir.path().join("test.db")).unwrap();
    let lean=Arc::new(LeanFramework);
    let workflow=Workflow::new(repo.clone(),lean,config);
    let id=setup(&repo,&workflow).await;
    workflow.execute(&id,"framework","").await.unwrap();
    let plan:serde_json::Value=repo.require(&id).unwrap().artifact("split_plan").unwrap().clone();
    assert_eq!(plan["recommended"],json!(false));
    assert_eq!(plan["parts"].as_array().unwrap().len(),0);
}

/// 模型把页数写成 "8-10页" 字符串也能宽容解析出首个数字。
#[tokio::test]
async fn string_page_estimates_are_parsed_leniently() {
    let plan=gdd_harness::domain::SplitPlan::evaluate(&[
        gdd_harness::domain::FrameworkSection{id:"a".into(),title:"甲".into(),purpose:"p".into(),requirements:vec![],visuals:vec![],acceptance:vec![],estimated_pages:8.0,module:String::new()},
        gdd_harness::domain::FrameworkSection{id:"b".into(),title:"乙".into(),purpose:"p".into(),requirements:vec![],visuals:vec![],acceptance:vec![],estimated_pages:28.0,module:String::new()},
    ]);
    assert_eq!(plan.estimated_total_pages,36.0);
    assert!(plan.recommended);
    let parsed:Result<gdd_harness::domain::FrameworkSection,_>=serde_json::from_value(json!({"id":"c","title":"丙","purpose":"p","requirements":[],"estimated_pages":"5-6页"}));
    assert_eq!(parsed.unwrap().estimated_pages,5.0);
}

/// 大密度长文档（191 页，17 章）：装箱后任何一卷不得显著超过 30 页上限，
/// 每卷至少一章，所有章节恰好覆盖一次。
#[tokio::test]
async fn dense_document_packing_avoids_oversized_final_part() {
    let sections:Vec<gdd_harness::domain::FrameworkSection>=(0..17).map(|i|gdd_harness::domain::FrameworkSection{
        id:format!("s{i:02}"),title:format!("第{i}章 系统规则密度"),purpose:"p".into(),
        requirements:(0..6).map(|j|format!("要求{i}-{j}")).collect(),
        visuals:vec![],acceptance:(0..5).map(|j|format!("验收{i}-{j}")).collect(),
        estimated_pages:11.0,module:String::new(),
    }).collect();
    let plan=gdd_harness::domain::SplitPlan::evaluate(&sections);
    assert!(plan.recommended);
    let pages:Vec<f32>=plan.parts.iter().map(|p|p.estimated_pages).collect();
    let total: f32 =pages.iter().sum();
    assert!((total-187.0).abs()<0.5,"分卷页数之和守恒：{pages:?}");
    for page in &pages { assert!(page<=&41.0,"单卷不超过上限+单章余量：{pages:?}"); }
    let mut ids:Vec<String>=plan.parts.iter().flat_map(|p|p.section_ids.clone()).collect();
    ids.sort();
    let mut expected:Vec<String>=(0..17).map(|i|format!("s{i:02}")).collect();
    expected.sort();
    assert_eq!(ids,expected,"覆盖全部章节且不重复");
    assert!(plan.parts.iter().all(|p|!p.section_ids.is_empty()));
}

/// 一键按建议创建分卷子项目：名称、目的、父项目记录与事件齐全。
#[tokio::test]
async fn split_project_creates_sub_projects() {
    let dir=tempfile::tempdir().unwrap();
    let config=Config::with_dirs(env!("CARGO_MANIFEST_DIR"),dir.path(),dir.path().join("outputs"),8766);
    config.init().unwrap();
    let repo=Repository::new(dir.path().join("test.db")).unwrap();
    let workflow=Workflow::new(repo.clone(),Arc::new(SizedFramework{pages:9.0}),config);
    let id=setup(&repo,&workflow).await;
    workflow.execute(&id,"framework","").await.unwrap();
    let created=workflow.split_project(&id).unwrap();
    assert!(created.len()>=2);
    for project in &created {
        assert!(project.name.contains("拆分测试"),"子项目名继承父名：{}",project.name);
        assert!(project.purpose.contains("【"),"目的含本卷章节清单");
        assert!(project.purpose.contains("要求："),"目的携带框架要求条目");
    }
    let parent=repo.require(&id).unwrap();
    assert_eq!(parent.artifacts["split_executed"].as_array().unwrap().len(),created.len());
    // 子文档项目挂在父项目下（parent_id），children 查询可见
    for child in &created {
        let stored=repo.require(&child.id).unwrap();
        assert_eq!(stored.parent_id.as_deref(),Some(id.as_str()),"子文档必须挂到父项目下");
    }
    let children=repo.children(&id).unwrap();
    assert_eq!(children.len(),created.len());
    assert!(children.iter().all(|c|c["name"].as_str().unwrap().contains("拆分测试")));
    // 级联删除父项目：子文档一并消失（含工作目录）
    let child_dirs:Vec<std::path::PathBuf>=created.iter().map(|c|repo.require(&c.id).unwrap().working_dir().unwrap()).collect();
    let deleted=workflow.delete_project(&id).unwrap();
    assert!(deleted>=1+created.len(),"删除数量含全部子文档：{deleted}");
    assert!(repo.get(&id).unwrap().is_none());
    for (child,dir) in created.iter().zip(child_dirs.iter()) {
        assert!(repo.get(&child.id).unwrap().is_none(),"子文档 {} 已级联删除",child.name);
        assert!(!dir.is_dir(),"子文档工作目录已删除");
    }
    // 知悉接口落标记（换一个项目验证：父项目已删，直接在另一个小项目上验证）
    let id2=setup(&repo,&workflow).await;
    workflow.acknowledge_split(&id2).unwrap();
    assert_eq!(repo.require(&id2).unwrap().artifacts["split_acknowledged"],json!(true));
}

/// 有模型 module 标注时按内容模块聚类：总纲聚成总文档、模块各成分文档、
/// 超预算模块再按页数切上/下；总文档必须排第一。
#[tokio::test]
async fn module_labels_cluster_into_master_and_sub_documents() {
    let section=|id:&str,title:&str,module:&str,pages:f32|gdd_harness::domain::FrameworkSection{
        id:id.into(),title:title.into(),purpose:"p".into(),requirements:vec![],visuals:vec![],acceptance:vec![],
        estimated_pages:pages,module:module.into()};
    let plan=gdd_harness::domain::SplitPlan::evaluate(&[
        section("a","设计目的与范围","总纲",3.0),
        section("b","数值预算与乘区总表","总纲",3.0),
        section("c","武器形态与连招树","武器形态系统",12.0),
        section("d","架势切换与识破边界","武器形态系统",12.0),
        section("e","武器异常与防误触","武器形态系统",12.0),
        section("f","敌人分档与韧性","敌人与Boss系统",6.0),
        section("g","Boss处决规则","敌人与Boss系统",6.0),
    ]);
    assert!(plan.recommended);
    assert_eq!(plan.parts.len(),4,"总纲 + 武器(36页切上下) + 敌人：{:?}",plan.parts.iter().map(|p|p.name.clone()).collect::<Vec<_>>());
    let master=&plan.parts[0];
    assert_eq!(master.role,"master");
    assert_eq!(master.name,"总纲");
    assert_eq!(master.section_ids,vec!["a".to_string(),"b".to_string()]);
    let weapon_parts:Vec<_>=plan.parts.iter().filter(|p|p.module=="武器形态系统").collect();
    assert_eq!(weapon_parts.len(),2,"36 页模块切成上/下");
    assert_eq!(weapon_parts[0].name,"武器形态系统·上");
    assert_eq!(weapon_parts[1].name,"武器形态系统·下");
    assert!(plan.parts.iter().all(|p|p.estimated_pages<=30.0+0.1),"每份不超过 30 页上限：{:?}",plan.parts.iter().map(|p|p.estimated_pages).collect::<Vec<_>>());
    assert_eq!(plan.parts.iter().map(|p|p.estimated_pages as i32).sum::<i32>(),54,"页数守恒");
}

/// 无模型标注时按标题关键词兜底分类，且始终保证总文档-分文档结构。
#[tokio::test]
async fn keyword_classifier_fallback_keeps_master_structure() {
    let section=|id:&str,title:&str,pages:f32|gdd_harness::domain::FrameworkSection{
        id:id.into(),title:title.into(),purpose:"p".into(),requirements:vec![],visuals:vec![],acceptance:vec![],
        estimated_pages:pages,module:String::new()};
    let plan=gdd_harness::domain::SplitPlan::evaluate(&[
        section("a","核心循环与资源模型",8.0),
        section("b","武器形态与连招树",12.0),
        section("c","敌人分档与Boss韧性",10.0),
        section("d","神秘子系统",9.0),
    ]);
    assert!(plan.recommended);
    assert_eq!(plan.parts[0].role,"master","核心循环命中的总纲关键词聚成总文档：{}",plan.parts[0].name);
    assert_eq!(plan.parts[0].name,"总纲");
    let modules:Vec<&str>=plan.parts.iter().filter(|p|p.role=="module").map(|p|p.module.as_str()).collect();
    assert!(modules.contains(&"武器与形态系统") && modules.contains(&"敌人与Boss系统") && modules.contains(&"扩展系统"),
        "无标注章节按关键词归类：{modules:?}");
}
