const $ = (selector) => document.querySelector(selector);
const state = { csrf: '', projects: [], project: null, detail: null, settings: {}, role: 'research', editing: false, timer: null };
const roles = { research: '调研策划', architect: '架构策划', writer: '文档执行策划', interaction: '交互策划', producer: '初级项目经理' };
const agentAnimations = {
  research: [`  o\n /|\\ \u{1F50D}\n / \\`, `  o.\n /|\\_\u{1F50D}\n /|`, ` _o\n |⟩\\ \u{1F50D}\n / \\`],
  architect: [` _o_\n |‾|_\u{1F4D0}\n / \\`, `  o\n /|\\ \u{1F4D0}\n / \\`, `  o\n /|⟨ \u{1F4D0}\n /|`],
  writer: [`  o\n /|\\\u{1F9F1}\u{1F9F1}\n / \\`, `  o_\n |\\ \u{1F9F1}\u{1F9F1}\n /|`, `  o\n |\\_\u{1F9F1}\u{1F9F1}\n / \\`],
  interaction: [`  o\n /|\\_\u2328\uFE0F\n / \\`, `  o/\n /| \u2328\uFE0F\n / \\`, `  o\n /|\\ \u261D\uFE0F\n /|`],
  producer: [`  o\n /|\\_\u{1F4CB}\n / \\`, `  o\n /| \u2713\u{1F4CB}\n /|`, ` _o\n |⟨ \u{1F4CB}\n / \\`],
};
const stages = [
  ['research', '调研分析', '寻找依据与撰写意见'], ['framework', '文档框架', '将意见落地为结构'],
  ['document', '文档撰写', '规则细化与参考图'], ['interaction', '交互补全', '状态、流程与线框图'],
  ['resources', '资源拆解', '功能、美术与音效'], ['review', '架构审核', '质量门禁与定稿'],
];
const statusText = { audit_ready: '文档已导入，等待结构审核', audit_done: '审核完成，查看问题报告', revision_planning: '正在分析修改影响范围', research_review: '请审阅调研意见', framework_review: '请确认文档框架', revision_review: '请确认修改影响范围', framework_approved: '框架已确认', interaction: '文档已生成，等待交互细化', resources: '交互已补全，等待资源拆解', review: '等待架构审核', approved: '审核通过，可导出', needs_human: '审核未通过，需要人工处理', interrupted: '执行中断，可检查并恢复' };
const safeUrl = (url) => /^https?:\/\//i.test(url || '') ? url : '#';
const esc = (value) => String(value ?? '').replace(/[&<>"']/g, (c) => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const toast = (message) => { $('#toast').textContent = message; $('#toast').classList.add('show'); clearTimeout(state.toast); state.toast = setTimeout(() => $('#toast').classList.remove('show'), 5500); };
async function api(path, options = {}) {
  const response = await fetch(path, { ...options, headers: { 'Content-Type': 'application/json', 'X-GDD-Token': state.csrf, ...(options.headers || {}) } });
  let body = {};
  try { body = await response.json(); } catch (_) {}
  if (!response.ok) throw new Error(body.detail || `请求失败 (${response.status})`);
  return body;
}
function openModal(content, wide = false) { $('#modal-content').innerHTML = content; $('#modal').classList.toggle('wide', wide); $('#modal-backdrop').hidden = false; }
function closeModal() { $('#modal-backdrop').hidden = true; $('#modal-content').innerHTML = ''; }
function showHome() { state.loadSeq = (state.loadSeq || 0) + 1; state.project = null; state.detail = null; clearTimeout(state.timer); stopRunAnimation(); $('#workspace').hidden = true; $('#home').hidden = false; renderProjects(); }
function statusBadge(status, simulated = false) { const waiting = status.includes('review') || status === 'needs_human'; const error = status === 'interrupted' || status === 'needs_human'; return `<span class="badge ${error ? 'error' : waiting ? 'waiting' : ''}">${esc(simulated && status === 'approved' ? '模拟审核 · 仅供验收' : statusText[status] || (status.startsWith('running:') ? '正在执行' : status))}</span>`; }
function startRunAnimation(roleKey) {
  stopRunAnimation();
  state.frameIdx = 0; state.tick = 0;
  const frames = agentAnimations[roleKey] || agentAnimations.research;
  $('#active-agent-icon').hidden = true;
  const pre = $('#agent-animation'); pre.hidden = false; pre.textContent = frames[0];
  state.animTimer = setInterval(() => {
    state.frameIdx += 1; state.tick += 1;
    pre.textContent = frames[state.frameIdx % frames.length];
    if (state.tick % 2 === 0) updateRunElapsed();
  }, 400);
  updateRunElapsed();
}
function stopRunAnimation() {
  if (state.animTimer) { clearInterval(state.animTimer); state.animTimer = null; }
  const pre = $('#agent-animation'); if (pre) { pre.hidden = true; pre.textContent = ''; }
  const icon = $('#active-agent-icon'); if (icon) icon.hidden = false;
  const elapsed = $('#run-elapsed'); if (elapsed) elapsed.textContent = '';
  state.runningSince = null;
}
function updateRunElapsed() {
  const el = $('#run-elapsed'); if (!el || !state.runningSince) return;
  const total = Math.max(0, Math.floor((Date.now() - state.runningSince) / 1000));
  const h = Math.floor(total / 3600), m = Math.floor(total % 3600 / 60), s = total % 60;
  const mm = String(m).padStart(2, '0'), ss = String(s).padStart(2, '0');
  el.textContent = `已运行 ${h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`}`;
}
function renderProjects() {
  const childrenCount = {};
  state.projects.forEach((p) => { if (p.parent_id) childrenCount[p.parent_id] = (childrenCount[p.parent_id] || 0) + 1; });
  const topLevel = state.projects.filter((p) => !p.parent_id);
  $('#project-count').textContent = `${topLevel.length} 个项目`;
  if (!state.projects.length) return;
  if (!topLevel.length) return;
  $('#projects').innerHTML = topLevel.map((p) => `<button class="project-card" data-project="${p.id}">${statusBadge(p.status, p.artifacts.review?.content?.summary?.includes('本地模拟审核'))}${childrenCount[p.id] ? `<span class="badge">子文档 ×${childrenCount[p.id]}</span>` : ''}<h3>${esc(p.name)}</h3><p>${esc(p.purpose)}</p><footer><span>参考：${esc(p.reference_text.slice(0, 30))}</span><span>第 ${p.revision} 版 →</span></footer></button>`).join('');
  document.querySelectorAll('[data-project]').forEach((el) => el.addEventListener('click', () => loadProject(el.dataset.project)));
}
function newProject() {
  openModal(`<h2 id="modal-title">新建策划文档</h2><p class="modal-intro">先说清楚想解决的设计问题与参考对象。调研 Agent 将据此检索资料，形成有来源的分析与撰写意见。</p><form id="create-form"><label class="field"><span>文档名称 *</span><input name="name" maxlength="120" required placeholder="例如：海岛营地生存玩法设计"></label><label class="field"><span>设计目的 *</span><textarea name="purpose" required placeholder="目标体验、需要解决的问题、期望的设计边界……"></textarea></label><label class="field"><span>参考对象 *</span><textarea name="references" required placeholder="游戏名称、具体版本或系统；可附参考链接"></textarea></label><div class="field-row"><label class="field"><span>目标平台</span><input name="platform" placeholder="PC / 移动端 / 主机"></label><label class="field"><span>目标受众</span><input name="audience" placeholder="核心玩家 / 休闲用户……"></label></div><div class="notice">创建后将启动调研，可能产生模型和搜索 API 调用费用。未配置密钥时会停在待配置状态，不会扣费。</div><div class="form-actions"><button type="button" class="secondary" data-close>取消</button><button class="primary" type="submit">创建并开始调研 →</button></div></form>`);
  $('#create-form').addEventListener('submit', async (event) => {
    event.preventDefault(); const data = Object.fromEntries(new FormData(event.target));
    const button = event.target.querySelector('[type=submit]'); button.disabled = true; button.textContent = '正在创建…';
    try { const result = await api('/api/projects', { method: 'POST', body: JSON.stringify(data) }); closeModal(); await refreshProjects(); await loadProject(result.project.id); } catch (error) { toast(error.message); button.disabled = false; button.textContent = '创建并开始调研 →'; }
  });
}
async function loadProject(id) {
  const seq = state.loadSeq = (state.loadSeq || 0) + 1;
  try { const detail = await api(`/api/projects/${id}`); if (seq !== state.loadSeq) return;
    state.detail = detail; state.project = detail.project; $('#home').hidden = true; $('#workspace').hidden = false; renderWorkspace(); schedulePoll();
  } catch (error) { toast(error.message); }
}
function schedulePoll() { clearTimeout(state.timer); const st = state.project?.status || ''; if (st.startsWith('running:')) state.timer = setTimeout(() => loadProject(state.project.id), 2500); else if (st === 'interrupted' || st === 'revision_planning') state.timer = setTimeout(() => loadProject(state.project.id), 5000); }
function currentStage() {
  const p = state.project;
  if (p.artifacts.project_type === 'document_review') { if (p.status.startsWith('running:audit')) return 'audit'; return p.status === 'audit_done' ? 'audit' : 'import'; }
  if (p.status === 'running:revise' || p.status === 'needs_human') return 'review';
  if (p.status.startsWith('running:')) return p.status.split(':')[1] === 'revision_plan' ? 'research' : p.status.split(':')[1];
  if (p.status === 'research_review') return 'research'; if (p.status === 'revision_review') return 'research';
  if (p.status === 'framework_review' || p.status === 'framework_approved') return 'framework';
  return p.status === 'approved' ? 'review' : p.status;
}
function stageCompleted(key) {
  if (key === 'document') return !!state.project.artifacts.interaction;
  if (key === 'review') return state.project.status === 'approved';
  return !!state.project.artifacts[key];
}
function renderWorkspace() {
  const p = state.project;
  $('#project-title').textContent = p.name; $('#project-meta').textContent = `第 ${p.revision} 版 · ${p.reference_text.slice(0, 80)} · 审核修订 ${p.review_round}/3`;
  const stage = currentStage(); const role = stage === 'audit' ? 'architect' : stage === 'import' ? 'producer' : stage === 'review' ? 'architect' : stage === 'research' || stage === 'revision_plan' ? 'research' : stage === 'framework' ? 'architect' : stage === 'document' ? 'writer' : stage === 'interaction' ? 'interaction' : stage === 'resources' ? 'producer' : 'architect';
  $('#active-agent').textContent = roles[role] || '架构策划';
  const auditType = p.artifacts.project_type === 'document_review';
  const stageSource = auditType ? [['import', '导入文档', '已撰写文档全文'], ['audit', '结构审核', '完整性与一致性']] : stages;
  $('#stage-list').innerHTML = stageSource.map(([key, title, description], i) => `<li data-number="${i+1}" class="${key === stage ? 'active' : (auditType ? key !== stage : stageCompleted(key)) ? 'done' : ''}"><strong>${title}</strong><small>${description}</small></li>`).join('');
  const running = p.status.startsWith('running:'); const error = p.status === 'interrupted' || p.status === 'needs_human';
  $('#status-banner').className = `status-banner ${running ? 'running ' : ''}${error ? 'error' : ''}`;
  const continueStage = (!running && !error) ? nextManualStage(p) : null;
  $('#status-banner').innerHTML = `<span>${running ? '◌' : error ? '!' : '●'}</span><span>${esc(p.error || (p.artifacts.review?.content?.summary?.includes('本地模拟审核') ? '模拟审核 · 仅供验收' : statusText[p.status]) || `当前状态 ${p.status}`)}</span>${running ? `<span id="run-elapsed" class="run-elapsed"></span><button class="secondary small" id="cancel-run">取消</button>` : continueStage ? `<button class="primary small" id="continue-run">继续：${manualStageLabels[continueStage]}</button>` : error && recoverStage() ? `<button class="secondary small" id="recover-run">恢复：${manualStageLabels[recoverStage()] || '从当前阶段恢复'}</button>` : p.status === 'audit_done' ? '<button class="secondary small" id="reaudit-run">重新审核</button>' : ''}`;
  if (running) {
    const startEvt = state.detail.events.find((e) => e.kind === 'stage' && e.message.startsWith('开始执行'));
    state.runningSince = startEvt ? new Date(startEvt.created_at).getTime() : Date.now();
    startRunAnimation(role);
  } else stopRunAnimation();
  const autorunButton = $('#autorun-toggle'); autorunButton.textContent = `全自动：${state.detail.autorun ? '开' : '关'}`; autorunButton.classList.toggle('active', !!state.detail.autorun);
  if ($('#cancel-run')) $('#cancel-run').onclick = () => action(`/api/projects/${p.id}/cancel`, '已请求取消；已发出的外部请求不会被重复提交');
  if ($('#recover-run')) $('#recover-run').onclick = () => action(`/api/projects/${p.id}/run/${recoverStage()}`, '正在恢复当前阶段');
  if ($('#reaudit-run')) $('#reaudit-run').onclick = () => action(`/api/projects/${p.id}/run/audit`, '正在重新进行结构审核');
  if ($('#continue-run')) $('#continue-run').onclick = () => action(`/api/projects/${p.id}/run/${continueStage}`, `正在继续：${manualStageLabels[continueStage]}`);
  $('#export-project').disabled = !(p.status === 'approved' || (p.artifacts.project_type === 'document_review' && p.status === 'audit_done'));
  $('#revise-project').style.display = p.artifacts.project_type === 'document_review' ? 'none' : ''; $('#asset-count').textContent = `(${state.detail.assets.length})`;
  renderArtifact(); renderAssets(); renderHistory();
  if (!state.editing) loadPreview();

  // 子文档项目：拆分产生的分文档挂在本项目下，独立走流水线但随父项目管理。
  const children = state.detail?.children || [];
  $('#tab-children-btn').hidden = !children.length;
  renderChildren(children);
  const parentChip = $('#parent-chip');
  if (parentChip) parentChip.hidden = !p.parent_id;
}
function recoverStage() { const p = state.project; if (p.artifacts.project_type === 'document_review') return p.status === 'audit_done' ? null : 'audit'; if (p.status === 'needs_human') return 'revise'; if (p.artifacts.review && p.artifacts.review.content && p.artifacts.review.content.approved === false) return 'revise'; if (!p.artifacts.research) return 'research'; if (p.artifacts.research && !p.artifacts.research.approved) return null; if (!p.artifacts.framework) return 'framework'; if (!p.artifacts.framework.approved) return null; if (!p.artifacts.document) return 'document'; if (!p.artifacts.interaction) return 'interaction'; if (!p.artifacts.resources) return 'resources'; return 'review'; }
const manualStageLabels = { audit: '结构审核', research: '调研分析', framework: '文档框架', document: '文档撰写', interaction: '交互补全', resources: '资源拆解', review: '架构审核', revise: '按审核意见修订复审' };
function nextManualStage(p) {
  if (p.artifacts.project_type === 'document_review') return p.status === 'audit_ready' ? 'audit' : null;
  switch (p.status) {
    case 'interaction': return 'interaction';
    case 'resources': return 'resources';
    case 'review': return (p.artifacts.review && !p.artifacts.review.content.approved) ? 'revise' : 'review';
    default: return null;
  }
}
function renderArtifact() {
  const p = state.project; const stage = currentStage();
  let key = stage; if (p.artifacts.project_type === 'document_review' && key === 'audit') key = 'audit_report';
  if (p.status === 'revision_review') key = 'revision_plan';
  if (stage === 'document' || stage === 'interaction' || stage === 'resources') key = 'document';
  const record = p.artifacts[key];
  if (!record) { $('#tab-deliverable').innerHTML = `<div class="empty-projects"><span>◇</span><h3>${p.status.startsWith('running:') ? '正在整理阶段产物' : '此阶段尚未开始'}</h3><p>${p.status.startsWith('running:') ? '工具调用和模型输出会写入日志。完成后请审阅，不会自动越过人工门禁。' : '完成前置阶段后，这里将展示产物。'}</p></div>`; return; }
  const content = record.content;
  if (key === 'audit_report') { $('#tab-deliverable').innerHTML = auditReportHtml(content, record.version); return; }
  let html = `<div class="artifact-title"><h2>${key === 'audit_report' ? '文档审核报告' : key === 'research' ? '调研与撰写意见' : key === 'framework' ? '文档框架' : key === 'review' ? '架构审核报告' : key === 'revision_plan' ? '修改影响范围' : '当前正文'}</h2><small>版本 ${record.version}${record.approved ? ' · 已确认' : ''}</small></div>`;
  if (key === 'research') html += researchHtml(content);
  else if (key === 'framework') html += frameworkHtml(content) + splitCardHtml(p);
  else if (key === 'review') html += reviewHtml(content);
  else if (key === 'revision_plan') html += `<div class="artifact-section"><h3>${content.research_needed ? '需要重新调研' : '沿用已确认调研'}</h3><p>${esc(content.reason)}</p></div><div class="artifact-section"><h3>受影响章节</h3><ul>${(content.affected_sections || []).map((x) => `<li>${esc(x)}</li>`).join('')}</ul></div>`;
  else { html += `<div class="artifact-section"><p>正文已完成当前阶段处理。请在“文档预览”中查看图文内容，或在下方查看 Markdown 源稿。</p><textarea class="json-editor" readonly>${esc(content.markdown)}</textarea></div>`; }
  if (['research', 'framework', 'revision_plan'].includes(key) && ['research_review', 'framework_review', 'revision_review'].includes(p.status)) {
    const split = p.artifacts?.split_plan?.content;
    const needAck = key === 'framework' && split?.recommended && !p.artifacts?.split_acknowledged?.content;
    const approveDisabled = needAck ? 'disabled title="先处理拆分评估：创建分卷项目，或确认仍按单文档撰写"' : '';
    html += `<div class="gate-form"><label for="gate-feedback">补充或修改意见</label><textarea id="gate-feedback" placeholder="写下需要补充、调整或删除的内容；Agent 将继续分析，直至你确认。"></textarea><div class="gate-actions"><button class="secondary" id="manual-gate">直接编辑 JSON</button><button class="secondary" id="send-feedback">提交反馈并重做</button><button class="primary" id="approve-gate" ${approveDisabled}>确认并进入下一阶段 →</button></div></div>`;
  }
  if (key === 'review' && !content.approved) {
    const hasArch = (content.findings || []).some((f) => f.owner === 'research' || f.owner === 'architect');
    const atCap = p.review_round >= 3;
    const ackButton = hasArch ? `<button class="secondary" id="ack-review">架构类问题已人工知悉，继续修订其余问题</button>` : '';
    // 达到三轮上限后仍保留两条出路：明确授权追加一轮 / 人工改稿（文档预览页编辑）。
    const primary = atCap
      ? `<button class="primary" id="authorize-round">明确继续：授权再修订一轮</button><button class="secondary" id="goto-manual-edit">人工修改正文</button><small class="manual-hint">或切到「文档预览」直接编辑 Markdown，保存后重新拆解与审核</small>`
      : `<button class="primary" id="retry-review">按审核意见修订并复审</button>`;
    html += `<div class="gate-actions">${ackButton}${primary}</div>`;
  }
  $('#tab-deliverable').innerHTML = html;
  if ($('#approve-gate')) $('#approve-gate').onclick = () => action(`/api/projects/${p.id}/stages/${key}/approve`, '已确认，正在进入下一阶段');
  if ($('#send-feedback')) $('#send-feedback').onclick = () => { const feedback = $('#gate-feedback').value.trim(); if (!feedback) return toast('请先填写反馈'); action(`/api/projects/${p.id}/stages/${key}/feedback`, '正在按反馈重做', { feedback }); };
  if ($('#manual-gate')) $('#manual-gate').onclick = () => editGate(key, content);
  if ($('#retry-review')) $('#retry-review').onclick = () => action(`/api/projects/${p.id}/run/revise`, '正在分派审核问题并修订');
  if ($('#ack-review')) $('#ack-review').onclick = () => action(`/api/projects/${p.id}/review/acknowledge`, '已记录人工知悉；正在修订其余问题');
  if ($('#authorize-round')) $('#authorize-round').onclick = () => action(`/api/projects/${p.id}/review/authorize-round`, '已授权追加一轮；正在修订并复审');
  if ($('#goto-manual-edit')) $('#goto-manual-edit').onclick = () => { document.querySelector('[data-tab="document"]').click(); toast('已切到文档预览；点击「编辑 Markdown」人工修改后保存'); };
  if ($('#create-split')) $('#create-split').onclick = () => action(`/api/projects/${p.id}/split`, '分卷项目已创建；可在项目列表查看');
  if ($('#ack-split')) $('#ack-split').onclick = () => action(`/api/projects/${p.id}/split/acknowledge`, '已记录：按单文档继续撰写');
  document.querySelectorAll('.jump-split').forEach((link) => { link.onclick = (event) => { event.preventDefault(); loadProject(link.dataset.id); }; });
}
function researchHtml(data) {
  return `<div class="artifact-section"><h3>方向判断</h3><p>${esc(data.summary)}</p></div><h3>参考对象分析</h3>${(data.findings || []).map((f) => `<div class="finding"><strong>${esc(f.topic)}</strong><small> · ${esc(f.confidence)} · 证据 ${(f.evidence_ids || []).map(esc).join(', ') || '无'}</small><p>${esc(f.observation)}</p><p><b>设计启示：</b>${esc(f.implication)}</p></div>`).join('')}<div class="artifact-section"><h3>具体撰写意见</h3><ul>${(data.writing_advice || []).map((x) => `<li>${esc(x)}</li>`).join('')}</ul></div><div class="artifact-section"><h3>设计建议</h3><ul>${(data.recommendations || []).map((x) => `<li>${esc(x)}</li>`).join('')}</ul></div>${(data.limitations || []).length ? `<div class="notice"><b>证据边界：</b>${data.limitations.map(esc).join('；')}</div>` : ''}`;
}
function frameworkHtml(data) { return `<div class="artifact-section"><p>${esc(data.summary)}</p></div>${(data.sections || []).map((s, i) => `<div class="finding"><strong>${i+1}. ${esc(s.title)}</strong>${s.estimated_pages ? `<small> · 预估 ${esc(String(s.estimated_pages))} 页</small>` : ''}<p>${esc(s.purpose)}</p><ul>${s.requirements.map((x) => `<li>${esc(x)}</li>`).join('')}</ul>${s.visuals.length ? `<small>图示：${s.visuals.map(esc).join('；')}</small>` : ''}</div>`).join('')}`; }
function splitCardHtml(p) {
  const record = p.artifacts?.split_plan;
  const split = record?.content;
  if (!split) return '';
  const pages = esc(String(split.estimated_total_pages));
  if (!split.recommended) return `<div class="notice"><b>撰写前拆分评估：</b>预估正文约 ${pages} 页，在单份文档 ${esc(String(split.page_limit))} 页上限内，可按单文档撰写。</div>`;
  const acknowledged = !!p.artifacts?.split_acknowledged?.content;
  const executed = p.artifacts?.split_executed?.content;
  const parts = (split.parts || []).map((part) => `<div class="finding"><strong>${esc(part.name)}</strong><small> · ${part.role === 'master' ? '总文档（统领口径）' : `分文档 · 模块「${esc(part.module)}」`} · 预估 ${esc(String(part.estimated_pages))} 页</small><p>${esc(part.title)}</p><p>章节：${(part.section_ids || []).map(esc).join('、')}</p></div>`).join('');
  const actions = executed
    ? `<div class="form-actions"><p class="modal-intro">已创建 ${executed.length} 个子文档项目（总文档-分文档结构）；父项目可改写为总纲或删除。</p>${(executed || []).map((c) => `<p><a href="#" class="jump-split" data-id="${esc(c.id)}">${esc(c.name)}</a></p>`).join('')}</div>`
    : `<div class="gate-actions"><button class="primary" id="create-split">按建议创建子文档项目</button><button class="secondary" id="ack-split">仍按单文档撰写（已知晓超页风险）</button></div>`;
  const ackNote = acknowledged && !executed ? `<p class="modal-intro">已记录：你选择按单文档继续撰写。</p>` : '';
  return `<div class="notice" style="border-left-color:#BF593B"><b>⚠️ 撰写前拆分评估：建议采用「总文档-分文档」结构（共 ${split.parts.length} 份）</b><br>${esc(split.advice)}</div>${parts}${actions}${ackNote}`;
}
function reviewHtml(data) { return `<div class="notice"><b>${data.approved ? '✓ 审核通过' : '审核未通过'}</b><br>${esc(data.summary)}</div>${(data.findings || []).map((f) => `<div class="review-item"><strong>${esc(f.section)} · ${esc(f.severity)} · ${roles[f.owner]}</strong><p>${esc(f.problem)}</p><p>修订建议：${esc(f.recommendation)}</p></div>`).join('')}`; }
function editGate(stage, content) {
  openModal(`<h2 id="modal-title">手动编辑阶段产物</h2><p class="modal-intro">保存前会进行结构校验；保存后仍需由你明确确认。</p><textarea id="gate-json" class="json-editor">${esc(JSON.stringify(content, null, 2))}</textarea><div class="form-actions"><button class="secondary" data-close>取消</button><button class="primary" id="save-gate">保存修改</button></div>`, true);
  $('#save-gate').onclick = () => action(`/api/projects/${state.project.id}/stages/${stage}/feedback`, '已保存手动修改', { content: $('#gate-json').value, feedback: '用户手动编辑阶段产物' }, true);
}
function renderAssets() {
  $('#assets-list').innerHTML = state.detail.assets.length ? `<div class="asset-grid">${state.detail.assets.map((a) => `<div class="asset-card"><img src="/api/projects/${state.project.id}/asset?path=${encodeURIComponent(a.local_path)}" alt="项目素材"><p>${esc(a.metadata.width)} × ${esc(a.metadata.height)} · ${esc(a.local_path)}</p><p>原图：<a href="${safeUrl(a.source_url)}" target="_blank" rel="noopener noreferrer">${esc(a.source_url)}</a></p>${a.source_page ? `<p>来源页：${esc(a.source_page)}</p>` : ''}</div>`).join('')}</div>` : '<p class="modal-intro">尚无已下载素材。检索到的候选不会自动算作项目素材。</p>';
  const evidence = state.detail.evidence.flatMap((e) => (e.payload.results || []).map((r) => ({ ...r, query: e.query })));
  $('#evidence-list').innerHTML = evidence.length ? evidence.map((r) => `<div class="evidence"><small>${esc(r.id || '')} · ${esc(r.site_name || '检索记录')}</small><br><a href="${safeUrl(r.url)}" target="_blank" rel="noopener noreferrer">${esc(r.title || r.url)}</a><p>${esc(r.snippet || r.summary || '')}</p><small>检索词：${esc(r.query)}</small></div>`).join('') : '<p class="modal-intro">尚无检索记录。</p>';
}
function renderHistory() {
  $('#versions-list').innerHTML = state.detail.versions.length ? state.detail.versions.slice().reverse().map((v) => `<div class="evidence"><b>${esc(v.stage)} · v${v.version}</b><small> ${esc(v.created_at)}</small><p>${esc(v.feedback || 'Agent 生成')}</p><details><summary>查看该版本</summary><pre>${esc(JSON.stringify(v.content, null, 2))}</pre></details></div>`).join('') : '<p>暂无版本记录</p>';
  $('#event-list').innerHTML = state.detail.events.map((e) => `<div class="event"><small>${esc(e.created_at.slice(0, 19).replace('T', ' '))}</small>${esc(e.message)}</div>`).join('');
}
async function loadPreview() { if (!state.project) return; try { const data = await api(`/api/projects/${state.project.id}/preview`); $('#document-preview').innerHTML = data.html || '<p class="modal-intro">正文将在框架确认后生成。</p>'; $('#document-editor').value = data.markdown; } catch (_) {} }
async function action(path, message, body = null, close = false) {
  try { await api(path, { method: body ? 'POST' : 'POST', body: body ? JSON.stringify(body) : undefined }); if (close) closeModal(); toast(message); await refreshProjects(); if (state.project) await loadProject(state.project.id); } catch (error) { toast(error.message); if (state.project) await loadProject(state.project.id); }
}
async function refreshProjects() { const data = await api('/api/bootstrap'); state.csrf = data.csrf_token; state.projects = data.projects; state.settings = data.roles; state.lan = !!data.deployment_lan; renderLanUrls(data.lan_urls || []); renderLanToggle(); renderProjects(); }
function renderLanToggle() {
  const stateEl = $('#lan-toggle-state'); if (!stateEl) return;
  stateEl.textContent = state.lan ? '：开' : '：关';
  $('#lan-toggle').title = state.lan ? '当前局域网部署：同网段机器可访问。点击切回仅本机。' : '当前仅本机部署。点击切换为局域网部署。';
}
function lanToggleModal() {
  const enabling = !state.lan;
  const body = enabling
    ? '切换为<b>局域网部署</b>后，同一局域网内的其他机器都能访问本工作台并使用全部功能（暂不区分用户）：包括创建/删除项目、修改与导出文档、消耗已配置的 API 额度。请确认这是可信网络。'
    : '切换为<b>仅本机部署</b>后，其他机器将无法访问（已打开的页面在刷新后会失败）。进行中的任务不受影响。';
  openModal(`<h2 id="modal-title">切换部署模式</h2><div class="notice">${body}</div><div class="form-actions"><button class="secondary" data-close>取消</button><button class="primary" id="confirm-lan-toggle">${enabling ? '切换为局域网部署' : '切换为仅本机部署'}</button></div>`);
  $('#confirm-lan-toggle').onclick = async () => {
    try {
      const data = await api('/api/deployment', { method: 'PUT', body: JSON.stringify({ lan: enabling }) });
      closeModal();
      toast(data.note ? `已切换；${data.note}` : (enabling ? `已切换为局域网部署：${(data.lan_urls || [])[0] || ''}` : '已切换为仅本机部署'));
      await refreshProjects();
    } catch (error) { toast(error.message); }
  };
}
function renderLanUrls(urls) {
  const box = $('#lan-urls'); if (!box) return;
  if (!urls.length) { box.hidden = true; return; }
  box.hidden = false;
  const links = urls.map((u) => `<a href="${esc(u)}" target="_blank" rel="noopener noreferrer">${esc(u)}</a>`).join('、');
  box.innerHTML = `<span>⌂</span> 局域网部署模式，同网段其他机器可访问：${links} <button class="copy-lan" type="button">复制地址</button>`;
  box.querySelector('.copy-lan').onclick = async () => { try { await navigator.clipboard.writeText(urls.join(String.fromCharCode(10))); toast('局域网地址已复制'); } catch (_) { toast('复制失败，请手动选择地址'); } };
}
function auditReportHtml(content, version) {
  const structure = content.structure || {};
  const findings = content.consistency_findings || [];
  const severityText = { high: '高', medium: '中', low: '低' };
  const missing = (structure.missing_sections || []).map((x) => `<li>${esc(x)}</li>`).join('');
  return `<div class="artifact-title"><h2>文档审核报告</h2><small>版本 ${version}</small></div>
    <div class="audit-report">
      <div class="artifact-section"><h3>一、结构完整性</h3>
        <p><b>识别到的设计目的：</b>${structure.design_purpose ? esc(structure.design_purpose) : '<em>未能识别出明确的设计目的</em>'}</p>
        <p><b>结构缺失章节：</b></p>${missing ? `<ul>${missing}</ul>` : '<p>未发现明显缺失的必要章节。</p>'}
        ${structure.comment ? `<p><b>结构评述：</b>${esc(structure.comment)}</p>` : ''}
      </div>
      <div class="artifact-section"><h3>二、前后一致性（含与设计目的不一致）</h3>
        ${findings.length ? findings.map((f) => `<div class="finding"><strong>${esc(f.section || '未标明章节')} · ${severityText[f.severity] || '中'}</strong><p>${esc(f.problem)}</p>${f.evidence ? `<div class="evidence">证据：${esc(f.evidence)}</div>` : ''}<p><b>建议：</b>${esc(f.recommendation)}</p></div>`).join('') : '<p>未发现明确的前后矛盾或与设计目的不一致之处。</p>'}
      </div>
      <div class="artifact-section"><h3>三、总体结论</h3><p>${esc(content.summary || '（未给出总结）')}</p></div>
    </div>`;
}

function auditProjectModal() {
  openModal(`<h2 id="modal-title">审核已有文档</h2><p class="modal-intro">导入已撰写好的策划文档，系统将审核：1) 是否具备从设计目的开始的完整结构；2) 前后内容是否一致、是否与设计目的一致；并生成问题报告。</p><form id="audit-form"><label class="field"><span>文档名称 *</span><input name="name" maxlength="120" required placeholder="例如：某玩法策划案审核"></label><label class="field"><span>从文件导入</span><input type="file" id="audit-file" accept=".md,.markdown,.txt"></label><label class="field"><span>文档内容 *</span><textarea id="audit-markdown" name="markdown" style="height:320px" required placeholder="粘贴完整 Markdown 文档，或选择上方 .md/.txt 文件自动填入"></textarea></label><div class="notice">审核只读原文，不修改原文档；报告可导出 Markdown/DOCX/ZIP。过长文档审核耗时相应增加。</div><div class="form-actions"><button type="button" class="secondary" data-close>取消</button><button class="primary" type="submit">导入并开始审核 →</button></div></form>`);
  $('#audit-file').addEventListener('change', async (event) => {
    const file = event.target.files[0]; if (!file) return;
    if (file.size > 2 * 1024 * 1024) { toast('文件超过 2 MiB 限制'); event.target.value = ''; return; }
    $('#audit-markdown').value = await file.text();
  });
  $('#audit-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const data = Object.fromEntries(new FormData(event.target));
    const button = event.target.querySelector('[type=submit]'); button.disabled = true; button.textContent = '正在导入并启动审核…';
    try { const result = await api('/api/projects/audit', { method: 'POST', body: JSON.stringify(data) }); closeModal(); await refreshProjects(); await loadProject(result.project.id); } catch (error) { toast(error.message); button.disabled = false; button.textContent = '导入并开始审核 →'; }
  });
}

function settingsModal(role = state.role) {
  state.role = role; const s = state.settings[role] || {};
  openModal(`<h2 id="modal-title">Agent 与搜索设置</h2><p class="modal-intro">每个角色独立配置。更改只影响后续执行；已保存的阶段快照不会被改写。</p><div class="settings-layout"><div class="role-list">${Object.entries(roles).map(([key, value]) => `<button data-role="${key}" class="${key === role ? 'active' : ''}">${value}</button>`).join('')}</div><form id="settings-form" class="setting-form"><div class="field-row"><label class="field"><span>模型</span><input name="model" value="${esc(s.model)}" required></label><label class="field"><span>Base URL</span><input name="base_url" value="${esc(s.base_url)}" required></label></div><div class="field-row"><label class="field"><span>温度</span><input name="temperature" type="number" min="0" max="2" step="0.1" value="${s.temperature}"></label><label class="field"><span>最大输出 Tokens</span><input name="max_tokens" type="number" min="512" max="65536" value="${s.max_tokens}"></label><label class="field"><span>思考模式</span><input name="thinking" value="${esc(s.thinking||'enabled')}" readonly class="readonly-field"><small>按当前策略强制开启（enabled）；输出预算已配 64K。</small></label></div><label class="field"><span>密钥环境变量名</span><input name="api_key_env" value="${esc(s.api_key_env)}"><small>显式保存的本地密钥优先；未保存时读取此环境变量。</small></label>${role === 'writer' ? `<label class="field"><span>视觉标注模型</span><input name="vision_model" value="${esc(s.vision_model || 'deepseek-flash')}"><small>仅用于观察已下载参考图并选择标注位置。</small></label>` : ''}<label class="field"><span>API Key ${s.key_configured ? '（已配置，留空保持不变）' : '（待配置）'}</span><input name="api_key" type="password" autocomplete="off" placeholder="不会回显、不会导出"></label><label class="field"><span>Skill 名称（逗号分隔）</span><input name="skills" value="${esc(s.skills.join(', '))}"></label><label class="field"><span>系统提示词</span><textarea name="prompt">${esc(s.prompt)}</textarea></label><div class="form-actions"><button class="primary" type="submit">保存此角色</button></div></form></div><div class="settings-footer"><h3>豆包图片搜索</h3><form id="search-key-form" class="field-row"><label class="field"><span>WEB_SEARCH_API_KEY</span><input name="api_key" type="password" placeholder="图片搜索专用密钥" autocomplete="off"></label><div class="form-actions"><button class="secondary" type="submit">保存搜索密钥</button></div></form><div class="notice">DeepSeek 用于模型、网页检索与抓取；豆包用于图片检索。图片仅作研究参考，请核对使用授权。参考图标注使用 writer 的 vision_model（默认 deepseek-flash）。</div></div>`, true);
  document.querySelectorAll('[data-role]').forEach((b) => b.onclick = () => settingsModal(b.dataset.role));
  $('#settings-form').onsubmit = async (event) => { event.preventDefault(); const data = Object.fromEntries(new FormData(event.target)); data.temperature = Number(data.temperature); data.max_tokens = Number(data.max_tokens); data.skills = data.skills.split(',').map((x) => x.trim()).filter(Boolean); if (!data.api_key) delete data.api_key; try { await api(`/api/settings/${role}`, { method: 'PUT', body: JSON.stringify(data) }); toast('角色设置已保存'); await refreshProjects(); settingsModal(role); } catch (error) { toast(error.message); } };
  $('#search-key-form').onsubmit = async (event) => { event.preventDefault(); const api_key = new FormData(event.target).get('api_key'); try { await api('/api/settings/search/key', { method: 'PUT', body: JSON.stringify({ api_key }) }); toast('图片搜索密钥已保存'); event.target.reset(); } catch (error) { toast(error.message); } };
}
function revisionModal() {
  openModal(`<h2 id="modal-title">修改现有文档</h2><p class="modal-intro">保留当前版本，先由架构策划分析修改范围，经你确认后才重做受影响阶段。</p><form id="revision-form"><label class="field"><span>修改目的 *</span><textarea name="purpose" required placeholder="希望解决什么问题，达到什么效果"></textarea></label><label class="field"><span>修改范围</span><textarea name="scope" placeholder="指定章节、系统或交互；留空由架构策划判断"></textarea></label><label class="field"><span>保留约束</span><textarea name="constraints" placeholder="哪些规则、结构、素材或表达不得改变"></textarea></label><div class="form-actions"><button class="secondary" type="button" data-close>取消</button><button class="primary" type="submit">分析影响范围 →</button></div></form>`);
  $('#revision-form').onsubmit = (event) => { event.preventDefault(); action(`/api/projects/${state.project.id}/revision`, '正在分析修改影响范围', Object.fromEntries(new FormData(event.target)), true); };
}
function exportModal() {
  openModal(`<h2 id="modal-title">${state.project?.artifacts?.project_type === 'document_review' ? '导出审核报告' : '交付文档与资料'}</h2><p class="modal-intro">${state.project?.artifacts?.project_type === 'document_review' ? '导出结构审核报告（Markdown/HTML/DOCX）与完整资料包。' : '将定稿 Markdown、HTML、DOCX、检索证据、图片与图示、审核历史和来源清单一并整理。审核通过才会生成定稿。'}</p><div class="notice">参考图片用于设计研究，可检索不代表获得再发布授权。交付前请核查来源与使用范围。</div><div class="form-actions"><button class="primary" id="generate-export">生成并整理交付包</button></div><div id="download-links"></div>`);
  $('#generate-export').onclick = async () => { const button = $('#generate-export'); button.disabled = true; button.textContent = '正在生成 DOCX 与归档…'; try { const data = await api(`/api/projects/${state.project.id}/export`); $('#download-links').innerHTML = `<p class="modal-intro">已保存至：${esc(data.directory)}</p><div class="form-actions"><a class="secondary" href="/api/projects/${state.project.id}/download/markdown">Markdown</a><a class="secondary" href="/api/projects/${state.project.id}/download/html">HTML</a><a class="secondary" href="/api/projects/${state.project.id}/download/docx">DOCX</a><a class="primary" href="/api/projects/${state.project.id}/download/zip">完整资料 ZIP</a></div>`; button.hidden = true; } catch (error) { toast(error.message); button.disabled = false; button.textContent = '生成并整理交付包'; } };
}
$('#lan-toggle').onclick = lanToggleModal;
$('#parent-chip').onclick = () => { if (state.project?.parent_id) loadProject(state.project.parent_id); };
$('#new-project').onclick = newProject; $('#audit-project').onclick = auditProjectModal; $('.brand').onclick = (e) => { e.preventDefault(); showHome(); }; $('#back-home').onclick = showHome; $('#open-settings').onclick = () => settingsModal(); $('#revise-project').onclick = revisionModal; $('#export-project').onclick = exportModal; $('#delete-project').onclick = deleteProjectModal;
function renderChildren(children) {
  const box = $('#children-list'); if (!box) return;
  box.innerHTML = children.length ? `<p class="modal-intro">本项目拆分出的子文档（总文档-分文档结构）。每个子文档独立走五角色流水线；删除本项目会一并删除全部子文档。</p><div class="projects">${children.map((c) => `<button class="project-card" data-child="${esc(c.id)}">${statusBadge(c.status)}<h3>${esc(c.name)}</h3><footer><span>点击进入子文档</span><span>${esc(statusText[c.status] || c.status)} →</span></footer></button>`).join('')}</div>` : '<p class="modal-intro">暂无子文档。框架确认阶段的拆分评估建议拆分并执行后，分文档会出现在这里。</p>';
  document.querySelectorAll('[data-child]').forEach((el) => el.addEventListener('click', () => loadProject(el.dataset.child)));
}
function deleteProjectModal() {
  const p = state.project; if (!p) return;
  const childCount = (state.detail?.children || []).length;
  const cascade = childCount ? `<br><b style="color:#A34430">并将级联删除 ${childCount} 个子文档项目</b>（含其全部正文、版本与工作目录）。` : '';
  openModal(`<h2 id="modal-title">删除项目</h2><div class="notice" style="border-left-color:#BF593B"><b>此操作不可恢复。</b>将永久删除：项目全部数据库记录（正文与所有版本、审核历史、检索证据、已下载素材、事件与运行日志）以及整个工作目录（正文导出、HTML/DOCX、图片与图示）。${cascade}</div><p class="modal-intro">这是强度最高的确认操作：请输入项目名称 <b style="color:#A34430">${esc(p.name)}</b> 以启用删除按钮。</p><div class="field"><span>项目名称</span><input id="delete-confirm-input" class="confirm-input" autocomplete="off" spellcheck="false"></div><div class="form-actions"><button class="secondary" data-close>取消</button><button class="danger" id="delete-confirm-btn" disabled>永久删除</button></div>`);
  const input = $('#delete-confirm-input'); const button = $('#delete-confirm-btn');
  input.focus();
  input.oninput = () => { button.disabled = input.value !== p.name; };
  button.onclick = async () => {
    if (input.value !== p.name) return;
    try { await api(`/api/projects/${p.id}`, { method: 'DELETE' }); closeModal(); toast('项目已永久删除'); state.project = null; await refreshProjects(); showHome(); } catch (error) { toast(error.message); }
  };
}
$('#autorun-toggle').onclick = async () => {
  const p = state.project; if (!p) return;
  const enable = !(state.detail && state.detail.autorun);
  try {
    await api(`/api/projects/${p.id}/autorun`, { method: 'PUT', body: JSON.stringify({ enabled: enable }) });
    toast(enable ? '已开启全自动流程：每步完成后自动确认进入下一步' : '已关闭全自动流程');
    await refreshProjects(); await loadProject(p.id);
    if (!enable) return;
    const cur = state.project;
    const gate = { research_review: 'research', framework_review: 'framework', revision_review: 'revision_plan' }[cur.status];
    if (gate) action(`/api/projects/${cur.id}/stages/${gate}/approve`, '全自动：已确认，进入下一阶段');
    else if (['interaction', 'resources'].includes(cur.status)) action(`/api/projects/${cur.id}/run/${cur.status}`, '全自动：继续下一阶段');
    else if (cur.status === 'review' && cur.artifacts.review && !cur.artifacts.review.content.approved) action(`/api/projects/${cur.id}/run/revise`, '全自动：按审核意见修订并复审');
    else if (cur.status === 'review') action(`/api/projects/${cur.id}/run/review`, '全自动：开始架构审核');
  } catch (error) { toast(error.message); }
};
$('.modal-close').onclick = closeModal; $('#modal-backdrop').addEventListener('click', (e) => { if (e.target === $('#modal-backdrop')) closeModal(); }); document.addEventListener('click', (e) => { if (e.target.matches('[data-close]')) closeModal(); }); document.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeModal(); });
document.querySelectorAll('[data-tab]').forEach((button) => button.onclick = () => { document.querySelectorAll('[data-tab]').forEach((b) => b.classList.toggle('active', b === button)); document.querySelectorAll('.tab-content').forEach((el) => el.hidden = el.id !== `tab-${button.dataset.tab}`); if (button.dataset.tab === 'document' && !state.editing) loadPreview(); });
$('#edit-document').onclick = async () => { if (!state.editing) { state.editing = true; $('#document-preview').hidden = true; $('#document-editor').hidden = false; $('#edit-document').textContent = state.project?.artifacts?.project_type === 'document_review' ? '保存并回到待审核' : '保存并重新进入资源阶段'; } else { try { await api(`/api/projects/${state.project.id}/document`, { method: 'PUT', body: JSON.stringify({ content: $('#document-editor').value }) }); state.editing = false; $('#document-preview').hidden = false; $('#document-editor').hidden = true; $('#edit-document').textContent = '编辑 Markdown'; toast(state.project?.artifacts?.project_type === 'document_review' ? '导入文档已保存；可重新进行结构审核' : '正文已保存；请继续资源拆解与审核'); await loadProject(state.project.id); } catch (error) { toast(error.message); } } };
refreshProjects().catch((error) => toast(error.message));
