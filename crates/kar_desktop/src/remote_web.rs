//! Zero-dependency mobile & browser bidirectional remote companion served by Kwork's Axum host.
//!
//! Styled to mirror Kwork's monochrome frosted-glass aesthetic (light & dark) and human-centric
//! zero-jargon Agent Space UX so non-AI teammates can scan a QR code, assign goals in plain
//! language, approve deliverables in one tap, and monitor team progress from any phone or browser.

use axum::{
    http::header,
    response::{IntoResponse, Response},
};

pub(crate) async fn handle_remote_companion_page() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        REMOTE_COMPANION_HTML,
    )
        .into_response()
}

const REMOTE_COMPANION_HTML: &str = r##"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,viewport-fit=cover">
<title>Kwork · 智能体空间</title>
<style>
:root{
  --bg:#f4f4f6;--surface:rgba(255,255,255,.84);--card:rgba(255,255,255,.94);--soft:rgba(24,24,27,.05);
  --line:rgba(24,24,27,.09);--line-strong:rgba(24,24,27,.16);
  --ink:#18181b;--text:#3f3f46;--muted:#71717a;--primary:#18181b;--on-primary:#ffffff;
  --accent:#0070d6;--accent-bg:rgba(0,112,214,.10);
  --green:#1e8a4f;--green-bg:rgba(30,138,79,.12);
  --amber:#b25e00;--amber-bg:rgba(232,176,0,.15);--amber-line:rgba(232,176,0,.38);
  --red:#c4320a;--red-bg:rgba(240,68,56,.11);
  --shadow:0 6px 24px -8px rgba(24,24,27,.10), 0 1px 3px rgba(24,24,27,.05);
}
@media (prefers-color-scheme:dark){
  :root{
    --bg:#0b0b0d;--surface:rgba(20,20,24,.82);--card:rgba(27,27,31,.92);--soft:rgba(255,255,255,.07);
    --line:rgba(255,255,255,.09);--line-strong:rgba(255,255,255,.16);
    --ink:#f4f4f5;--text:#d4d4d8;--muted:#a1a1aa;--primary:#f4f4f5;--on-primary:#111113;
    --accent:#4fb0fe;--accent-bg:rgba(79,176,254,.16);
    --green:#7dcf9f;--green-bg:rgba(125,207,159,.15);
    --amber:#ffb35c;--amber-bg:rgba(230,194,77,.16);--amber-line:rgba(230,194,77,.35);
    --red:#ff8a7a;--red-bg:rgba(255,107,95,.15);
    --shadow:0 10px 28px -8px rgba(0,0,0,.45);
  }
}
*{box-sizing:border-box;-webkit-tap-highlight-color:transparent}
html,body{margin:0;padding:0;background:var(--bg);color:var(--ink);font:14px/1.55 -apple-system,BlinkMacSystemFont,"SF Pro Text","PingFang SC","Inter",system-ui,sans-serif;min-height:100dvh;-webkit-font-smoothing:antialiased}
button,input,textarea,select{font:inherit;color:inherit}
.app{max-width:860px;margin:0 auto;min-height:100dvh;display:flex;flex-direction:column}
.topbar{position:sticky;top:0;z-index:20;display:flex;align-items:center;justify-content:space-between;gap:10px;padding:12px 18px;background:var(--surface);backdrop-filter:blur(18px);-webkit-backdrop-filter:blur(18px);border-bottom:1px solid var(--line)}
.brand{display:flex;align-items:center;gap:9px;font-weight:600;letter-spacing:-.01em}
.brand-dot{width:8px;height:8px;border-radius:99px;background:var(--green);box-shadow:0 0 0 3px var(--green-bg)}
.brand-dot.off{background:var(--muted);box-shadow:none}
.pill{display:inline-flex;align-items:center;gap:5px;padding:3px 10px;border-radius:999px;font-size:11.5px;font-weight:500;background:var(--soft);color:var(--text)}
.pill.accent{background:var(--accent-bg);color:var(--accent)}
.pill.green{background:var(--green-bg);color:var(--green)}
.pill.amber{background:var(--amber-bg);color:var(--amber)}
.pill.red{background:var(--red-bg);color:var(--red)}
.tabs{display:flex;gap:6px;padding:9px 18px;background:var(--surface);backdrop-filter:blur(16px);border-bottom:1px solid var(--line);overflow-x:auto}
.tab{border:0;background:transparent;padding:6px 14px;border-radius:999px;font-size:13px;font-weight:500;color:var(--muted);cursor:pointer;white-space:nowrap;transition:background .15s,color .15s}
.tab.active{background:var(--soft);color:var(--ink)}
main{flex:1;padding:18px;display:flex;flex-direction:column;gap:16px;padding-bottom:96px}
.card{background:var(--card);border:1px solid var(--line);border-radius:16px;padding:16px 18px;display:flex;flex-direction:column;gap:12px;box-shadow:var(--shadow)}
.hero-composer{border-radius:18px;padding:14px 16px}
.hero-input-row{display:flex;align-items:center;gap:10px}
.hero-input{flex:1;border:0!important;background:transparent!important;padding:6px 2px!important;font-size:15px!important}
.card-title{font-weight:600;font-size:15px;display:flex;align-items:center;justify-content:space-between;gap:8px}
.muted{color:var(--muted);font-size:12.5px}
.row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.between{justify-content:space-between}
.field{display:flex;flex-direction:column;gap:5px}
.field label{font-size:12px;color:var(--muted);font-weight:500}
input[type=text],input[type=password],textarea,select{width:100%;background:var(--soft);border:1px solid var(--line);border-radius:11px;padding:9px 12px;outline:none;transition:border-color .15s}
input:focus,textarea:focus,select:focus{border-color:var(--accent)}
textarea{resize:vertical;min-height:68px}
.btn{border:1px solid var(--line);background:var(--soft);color:var(--ink);border-radius:999px;padding:7px 14px;font-size:13px;font-weight:500;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:6px;transition:opacity .12s,transform .08s}
.btn:active{transform:scale(.97)}
.btn.primary{background:var(--primary);border-color:transparent;color:var(--on-primary)}
.btn.green{background:var(--green-bg);border-color:transparent;color:var(--green)}
.btn.amber{background:var(--amber-bg);border-color:transparent;color:var(--amber)}
.btn.danger{background:var(--red-bg);border-color:transparent;color:var(--red)}
.btn.sm{padding:5px 11px;font-size:12px}
.btn:disabled{opacity:.45;cursor:not-allowed}
details summary{cursor:pointer;font-size:12px;color:var(--muted);user-select:none;list-style:none}
details summary::-webkit-details-marker{display:none}
.msg{padding:12px 14px;border-radius:14px;border:1px solid var(--line);background:var(--card);white-space:pre-wrap;word-break:break-word;font-size:13.5px}
.msg.user{background:var(--soft);border-color:transparent;margin-left:24px}
.msg-head{font-size:11.5px;font-weight:600;color:var(--muted);margin-bottom:4px;display:flex;justify-content:space-between}
.composer{position:fixed;bottom:0;left:0;right:0;z-index:25;background:var(--surface);backdrop-filter:blur(18px);-webkit-backdrop-filter:blur(18px);border-top:1px solid var(--line);padding:10px 14px calc(10px + env(safe-area-inset-bottom))}
.composer-inner{max-width:860px;margin:0 auto;display:flex;gap:8px;align-items:flex-end}
.composer-inner textarea{min-height:40px;max-height:130px;padding:9px 12px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(270px,1fr));gap:12px}
.issue-card{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:14px 16px;display:flex;flex-direction:column;gap:9px;box-shadow:var(--shadow)}
.issue-card.needs-you{border-color:var(--amber-line);background:color-mix(in srgb,var(--amber-bg) 28%,var(--card))}
.outcome-box{font-size:12.5px;color:var(--text);background:var(--soft);border-radius:10px;padding:9px 11px;line-height:1.5}
.code-input{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:24px;letter-spacing:.30em;text-align:center;font-weight:600}
.toast{position:fixed;top:64px;left:50%;transform:translateX(-50%);z-index:50;background:var(--ink);color:var(--bg);padding:8px 16px;border-radius:999px;font-size:12.5px;font-weight:500;box-shadow:0 8px 24px rgba(0,0,0,.22);display:none}
.perm-card{border-color:var(--amber-line);background:color-mix(in srgb,var(--amber-bg) 35%,var(--card))}
.hidden{display:none!important}
</style>
</head>
<body>
<div class="app">
  <header class="topbar">
    <div class="brand">
      <span id="connDot" class="brand-dot off"></span>
      <span id="hostTitle">Kwork · 智能体空间</span>
      <span id="modeBadge" class="pill hidden"></span>
    </div>
    <div class="row">
      <button id="btnRefresh" class="btn sm hidden" onclick="refreshAll()">刷新</button>
      <button id="btnUnpair" class="btn sm hidden" onclick="unpair()">退出</button>
    </div>
  </header>

  <nav id="navTabs" class="tabs hidden">
    <button class="tab active" data-tab="space" onclick="switchTab('space')">协作台</button>
    <button class="tab" data-tab="chat" onclick="switchTab('chat')">实时对话</button>
    <button class="tab" data-tab="pool" onclick="switchTab('pool')">团队与经验</button>
  </nav>

  <main>
    <!-- Pairing Screen -->
    <section id="pairView" class="card" style="max-width:440px;margin:32px auto;width:100%">
      <div class="card-title">加入团队智能体空间</div>
      <div class="muted">输入电脑端 Kwork 显示的 6 位邀请码即可加入，无需安装软件就能交代任务、看进度、帮拍板。</div>
      <div class="field">
        <label>6 位邀请码</label>
        <input id="pairCode" class="code-input" type="text" inputmode="numeric" maxlength="7" placeholder="000 000">
      </div>
      <div class="field">
        <label>你的称呼 / 设备</label>
        <input id="pairDevice" type="text" placeholder="例如：林知行 · iPhone">
      </div>
      <div class="field">
        <label>协作方式</label>
        <select id="pairRole">
          <option value="controller">参与协作（交代任务 / 帮拍板 / 讨论）</option>
          <option value="viewer">只看进度（仅查看不修改）</option>
        </select>
      </div>
      <button id="pairBtn" class="btn primary" onclick="doPair()">立即加入</button>
      <div id="pairErr" class="muted" style="color:var(--red)"></div>
    </section>

    <!-- Workspace Tab -->
    <section id="tab-space" class="hidden" style="display:flex;flex-direction:column;gap:14px">
      <div class="card hero-composer">
        <div class="hero-input-row">
          <input id="newTitle" class="hero-input" type="text" placeholder="说一句想让团队完成的事，例如：整理本周进展做成汇报…" onkeydown="if(event.key==='Enter')createRemoteIssue()">
          <button class="btn primary sm" onclick="createRemoteIssue()">交给团队 ↗</button>
        </div>
        <div class="row between">
          <span class="pill accent">✨ 自动安排最合适的团队</span>
          <span id="rolePill" class="muted"></span>
        </div>
        <details>
          <summary>更多要求（选填）▾</summary>
          <div style="display:flex;flex-direction:column;gap:10px;margin-top:10px">
            <textarea id="newDesc" placeholder="补充背景、格式要求或受众（可选）"></textarea>
            <div class="row">
              <select id="newAssignee" style="flex:1;min-width:150px"></select>
              <select id="newPriority" style="width:110px">
                <option value="medium">普通</option>
                <option value="high">高优</option>
                <option value="urgent">紧急</option>
                <option value="low">不急</option>
              </select>
            </div>
            <div class="row between">
              <label class="row muted" style="gap:5px;cursor:pointer">
                <input id="newAutoDispatch" type="checkbox" checked> 交代后立即开工
              </label>
              <label class="row muted" style="gap:5px;cursor:pointer">
                <input id="newWorktree" type="checkbox"> 独立分支副本（研发用）
              </label>
            </div>
          </div>
        </details>
      </div>

      <div class="row" id="laneFilters"></div>
      <div id="issuesList" class="grid"></div>
    </section>

    <!-- Live Chat Tab -->
    <section id="tab-chat" class="hidden" style="display:flex;flex-direction:column;gap:12px">
      <div id="permBox" class="hidden"></div>
      <div id="chatMessages" style="display:flex;flex-direction:column;gap:10px"></div>
    </section>

    <!-- Teams & Playbooks Tab -->
    <section id="tab-pool" class="hidden" style="display:flex;flex-direction:column;gap:14px">
      <div class="card">
        <div class="card-title">多角色协作团队</div>
        <div id="squadsGrid" class="grid"></div>
      </div>
      <div class="card">
        <div class="card-title">已沉淀的团队经验</div>
        <div id="playbooksGrid" class="grid"></div>
      </div>
      <div class="card">
        <div class="card-title">AI 协作助理</div>
        <div id="agentsGrid" class="grid"></div>
      </div>
    </section>
  </main>

  <div id="chatComposer" class="composer hidden">
    <div class="composer-inner">
      <textarea id="promptInput" rows="1" placeholder="说一句指示，或在推进过程中直接补充…"></textarea>
      <button class="btn sm" onclick="sendChatAction('steer')">补充</button>
      <button class="btn primary sm" onclick="sendChatAction('send')">发送</button>
      <button class="btn danger sm" onclick="sendChatAction('abort')">暂停</button>
    </div>
  </div>
</div>
<div id="toast" class="toast"></div>

<script>
const LS_KEY = 'kwork_remote_auth_v1';
let auth = null;
let spaceData = null;
let chatData = null;
let currentTab = 'space';
let laneFilter = 'all';
let pollTimer = null;

const PERSONA = {
  aster: '全能协作助理',
  claude: '深度审校专家',
  codex: '高效执行专家',
  cursor: '产品与页面搭档',
  kimi: '长资料调研专家',
  qwen: '中文方案助手'
};
function friendlyAgent(id, fallback){ return PERSONA[id] || fallback || id; }

function focusLaneOf(col){
  if (col === 'in_review' || col === 'blocked') return 'needs_you';
  if (col === 'in_progress' || col === 'queued') return 'active';
  if (col === 'done') return 'delivered';
  return 'up_next';
}
const LANE_META = {
  all: { label: '全部', pill: '' },
  needs_you: { label: '待我拍板', pill: 'amber' },
  active: { label: '正在推进', pill: 'accent' },
  up_next: { label: '计划中', pill: '' },
  delivered: { label: '已交付', pill: 'green' }
};

function toast(msg, warn){
  const el = document.getElementById('toast');
  el.textContent = msg;
  el.style.background = warn ? 'var(--red)' : 'var(--ink)';
  el.style.color = warn ? '#fff' : 'var(--bg)';
  el.style.display = 'block';
  clearTimeout(toast._t);
  toast._t = setTimeout(()=>{ el.style.display = 'none'; }, 2800);
}
function uuid(){
  if (crypto && crypto.randomUUID) return crypto.randomUUID();
  return 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, c => {
    const r = Math.random()*16|0; return (c==='x'?r:(r&3|8)).toString(16);
  });
}
function esc(s){
  return String(s||'').replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
}
async function api(path, opts={}){
  const headers = Object.assign({'content-type':'application/json'}, opts.headers||{});
  if (auth && auth.token) headers['authorization'] = 'Bearer ' + auth.token;
  const res = await fetch(path, Object.assign({}, opts, {headers}));
  const txt = await res.text();
  let data = {};
  try { data = txt ? JSON.parse(txt) : {}; } catch(_) {}
  if (!res.ok) throw new Error(data.error || ('HTTP ' + res.status));
  return data;
}
function init(){
  const params = new URLSearchParams(location.search);
  if (params.get('code')) document.getElementById('pairCode').value = params.get('code');
  const ua = /iPhone|iPad|Android/i.test(navigator.userAgent) ? '手机端' : '浏览器';
  document.getElementById('pairDevice').value = ua;
  try {
    const saved = localStorage.getItem(LS_KEY);
    if (saved) auth = JSON.parse(saved);
  } catch(_){}
  if (auth && auth.token) enterConnected();
}
async function doPair(){
  const code = document.getElementById('pairCode').value.replace(/\s+/g,'');
  const device_name = document.getElementById('pairDevice').value.trim() || '协同设备';
  const requested_role = document.getElementById('pairRole').value;
  const err = document.getElementById('pairErr');
  err.textContent = '';
  if (code.length !== 6) { err.textContent = '请输入完整 6 位邀请码'; return; }
  document.getElementById('pairBtn').disabled = true;
  try {
    const res = await api('/v1/pair', {
      method: 'POST',
      body: JSON.stringify({ code, device_name, requested_role })
    });
    auth = res;
    localStorage.setItem(LS_KEY, JSON.stringify(auth));
    toast('已加入 ' + (res.host_name || 'Kwork') + ' 智能体空间');
    enterConnected();
  } catch (e) {
    err.textContent = e.message;
  } finally {
    document.getElementById('pairBtn').disabled = false;
  }
}
function unpair(){
  localStorage.removeItem(LS_KEY);
  auth = null;
  clearInterval(pollTimer);
  document.getElementById('pairView').classList.remove('hidden');
  document.getElementById('navTabs').classList.add('hidden');
  document.getElementById('btnRefresh').classList.add('hidden');
  document.getElementById('btnUnpair').classList.add('hidden');
  document.getElementById('chatComposer').classList.add('hidden');
  document.getElementById('connDot').classList.add('off');
  ['space','chat','pool'].forEach(t => document.getElementById('tab-'+t).classList.add('hidden'));
}
function enterConnected(){
  document.getElementById('pairView').classList.add('hidden');
  document.getElementById('navTabs').classList.remove('hidden');
  document.getElementById('btnRefresh').classList.remove('hidden');
  document.getElementById('btnUnpair').classList.remove('hidden');
  document.getElementById('connDot').classList.remove('off');
  document.getElementById('hostTitle').textContent = (auth.host_name || 'Kwork') + ' · 智能体空间';
  document.getElementById('rolePill').textContent = auth.role === 'controller' ? '协作模式' : '只读模式';
  switchTab(currentTab);
  refreshAll();
  clearInterval(pollTimer);
  pollTimer = setInterval(refreshAll, 3500);
}
function switchTab(tab){
  currentTab = tab;
  document.querySelectorAll('.tab').forEach(el => el.classList.toggle('active', el.dataset.tab === tab));
  ['space','chat','pool'].forEach(t => document.getElementById('tab-'+t).classList.toggle('hidden', t !== tab));
  document.getElementById('chatComposer').classList.toggle('hidden', tab !== 'chat' || !auth || auth.role !== 'controller');
}
async function refreshAll(){
  if (!auth) return;
  try {
    const [sp, ch] = await Promise.all([
      api('/v1/space'),
      api('/v1/chat/messages').catch(()=>null)
    ]);
    spaceData = sp;
    chatData = ch;
    renderSpace();
    renderChat();
    renderPool();
  } catch (e) {
    if (/401|403|未授权|撤销|过期/.test(e.message)) {
      toast('连接已失效，请重新扫码加入', true);
      unpair();
    }
  }
}
function renderSpace(){
  if (!spaceData || !spaceData.space) return;
  const sp = spaceData.space;
  const mb = document.getElementById('modeBadge');
  mb.textContent = sp.mode === 'shared_team' ? '团队共享' : '个人空间';
  mb.classList.remove('hidden');

  const sel = document.getElementById('newAssignee');
  const prev = sel.value;
  let opts = '<option value="auto">✨ 智能自动匹配（推荐）</option>';
  (sp.squads||[]).forEach(sq => {
    opts += `<option value="squad:${esc(sq.id)}">团队 · ${esc(sq.name)}</option>`;
  });
  (sp.agents||[]).forEach(a => {
    opts += `<option value="agent:${esc(a.id)}">助理 · ${esc(friendlyAgent(a.id, a.display_name))}</option>`;
  });
  sel.innerHTML = opts;
  if (prev) sel.value = prev;

  const issues = sp.issues || [];
  const counts = { all: issues.length, needs_you: 0, active: 0, up_next: 0, delivered: 0 };
  issues.forEach(i => { counts[focusLaneOf(i.column)]++; });
  document.getElementById('laneFilters').innerHTML = Object.keys(LANE_META).map(k => {
    const active = laneFilter === k;
    const extra = k === 'needs_you' && counts.needs_you > 0 && !active ? 'amber' : '';
    return `<button class="btn sm ${active?'primary':extra}" onclick="laneFilter='${k}';renderSpace()">${LANE_META[k].label} ${counts[k]||0}</button>`;
  }).join('');

  const visible = issues.filter(i => laneFilter === 'all' || focusLaneOf(i.column) === laneFilter);
  const list = document.getElementById('issuesList');
  if (!visible.length) {
    list.innerHTML = '<div class="card muted">这里暂时空空的。在上方说一句想办的事，团队会立刻开工。</div>';
    return;
  }
  const canEdit = auth && auth.role === 'controller';
  list.innerHTML = visible.map(i => {
    const lane = focusLaneOf(i.column);
    const meta = LANE_META[lane];
    const asg = formatAssignee(sp, i.assignee);
    const review = i.column === 'in_review' && canEdit ? `
      <div class="row" style="margin-top:2px">
        <button class="btn green sm" onclick="spaceAct({action:'approve_review',issue_id:'${i.id}'})">✓ 认可通过</button>
        <button class="btn sm" onclick="askChanges('${i.id}')">提修改意见</button>
      </div>` : '';
    const startBtn = (i.column === 'backlog' || i.column === 'blocked') && canEdit ?
      `<button class="btn primary sm" onclick="spaceAct({action:'dispatch_issue',issue_id:'${i.id}'})">开始推进</button>` : '';
    return `<div class="issue-card ${lane==='needs_you'?'needs-you':''}">
      <div class="row between">
        <span class="pill ${meta.pill}">${esc(meta.label)}</span>
        <span class="muted" style="font-size:11.5px">${esc(asg)}</span>
      </div>
      <div style="font-weight:600;font-size:14.5px">${esc(i.title)}</div>
      ${i.last_output_summary ? `<div class="outcome-box">${esc(i.last_output_summary.slice(0,180))}</div>` :
        (i.description ? `<div class="muted">${esc(i.description.slice(0,120))}</div>` : '')}
      ${review || (startBtn ? `<div class="row">${startBtn}</div>` : '')}
    </div>`;
  }).join('');
}
function formatAssignee(sp, a){
  if (!a || a.kind === 'unassigned') return '待安排';
  if (a.kind === 'agent') {
    const f = (sp.agents||[]).find(x => x.id === a.agent_id);
    return friendlyAgent(a.agent_id, f ? f.display_name : a.agent_id);
  }
  if (a.kind === 'squad') {
    const f = (sp.squads||[]).find(x => x.id === a.squad_id);
    return f ? f.name : '协作团队';
  }
  const m = (sp.members||[]).find(x => x.id === a.member_id);
  return m ? m.name : '同事';
}
async function createRemoteIssue(){
  const title = document.getElementById('newTitle').value.trim();
  if (!title) { toast('请先说一句想让团队完成的事', true); return; }
  const description = document.getElementById('newDesc').value.trim();
  const priority = document.getElementById('newPriority').value;
  const worktree_isolation = document.getElementById('newWorktree').checked;
  const auto_dispatch = document.getElementById('newAutoDispatch').checked;
  const rawAsg = document.getElementById('newAssignee').value;
  let assignee = { kind: 'unassigned' };
  if (rawAsg.startsWith('agent:')) assignee = { kind:'agent', agent_id: rawAsg.slice(6) };
  else if (rawAsg.startsWith('squad:')) assignee = { kind:'squad', squad_id: rawAsg.slice(6) };
  await spaceAct({
    action: 'create_issue',
    title, description, priority, assignee, worktree_isolation, auto_dispatch,
    source_channel: '手机端协同'
  });
  document.getElementById('newTitle').value = '';
  document.getElementById('newDesc').value = '';
}
async function askChanges(id){
  const note = prompt('告诉团队哪里需要修改（例如：开头先给结论、补一张对比表）：');
  if (!note || !note.trim()) return;
  await spaceAct({ action:'request_changes', issue_id: id, feedback: note.trim() });
}
async function spaceAct(payload){
  try {
    const r = await api('/v1/space/action', { method:'POST', body: JSON.stringify(payload) });
    toast(r.message || '已同步到团队空间');
    await refreshAll();
  } catch(e) { toast(e.message, true); }
}
function renderChat(){
  const box = document.getElementById('chatMessages');
  const permBox = document.getElementById('permBox');
  if (!chatData) {
    box.innerHTML = '<div class="card muted">当前没有打开的实时对话。你可以在「协作台」直接交代新事项。</div>';
    permBox.classList.add('hidden');
    return;
  }
  const perms = chatData.pending_permissions || [];
  if (perms.length && auth.role === 'controller') {
    permBox.classList.remove('hidden');
    permBox.innerHTML = perms.map(p => `<div class="card perm-card">
      <div class="card-title"><span>需要你确认授权</span><span class="pill amber">${esc(p.method||'确认')}</span></div>
      <div class="muted">${esc(p.summary||'助理请求执行下一步操作')}</div>
      <div class="row">
        <button class="btn green sm" onclick="decidePerm('${esc(p.id)}', true)">同意继续</button>
        <button class="btn danger sm" onclick="decidePerm('${esc(p.id)}', false)">先拒绝</button>
      </div>
    </div>`).join('');
  } else {
    permBox.classList.add('hidden');
  }
  const msgs = chatData.messages || [];
  if (!msgs.length) {
    box.innerHTML = '<div class="card muted">暂无对话记录，在下方输入即可与团队同步沟通。</div>';
    return;
  }
  box.innerHTML = msgs.map(m => `<div class="msg ${m.role==='user'?'user':''}">
    <div class="msg-head"><span>${m.role==='user'?'我':'AI 助理'}</span><span>${esc(m.status||'')}</span></div>
    <div>${esc(m.text)}</div>
  </div>`).join('');
}
async function sendChatAction(kind){
  const input = document.getElementById('promptInput');
  const text = input.value.trim();
  let action = null;
  if (kind === 'abort') action = { kind: 'abort_turn' };
  else {
    if (!text) return;
    action = kind === 'steer' ? { kind:'steer_or_queue', text } : { kind:'send_prompt', text };
  }
  try {
    const res = await api('/v1/command', {
      method: 'POST',
      body: JSON.stringify({ request_id: uuid(), action })
    });
    if (res.outcome && res.outcome.state === 'rejected') {
      toast(res.outcome.reason || '操作未通过', true);
    } else {
      if (kind !== 'abort') input.value = '';
      toast(kind === 'abort' ? '已暂停当前执行' : '已送达团队空间');
      setTimeout(refreshAll, 500);
    }
  } catch(e) { toast(e.message, true); }
}
async function decidePerm(pending_id, allow){
  try {
    await api('/v1/command', {
      method: 'POST',
      body: JSON.stringify({ request_id: uuid(), action: { kind:'decide_permission', pending_id, allow } })
    });
    toast(allow ? '已同意继续' : '已拒绝该操作');
    setTimeout(refreshAll, 400);
  } catch(e) { toast(e.message, true); }
}
function renderPool(){
  if (!spaceData || !spaceData.space) return;
  const sp = spaceData.space;
  document.getElementById('squadsGrid').innerHTML = (sp.squads||[]).map(sq => `<div class="issue-card">
    <strong>${esc(sq.name)}</strong>
    <div class="muted">${esc(sq.description)}</div>
    <div class="row">${(sq.stages||[]).map((st,idx) => `<span class="pill">${idx+1}. ${esc(st.name)}</span>`).join('')}
      <span class="pill amber">你来拍板</span>
    </div>
  </div>`).join('') || '<div class="muted">暂无协作团队</div>';

  document.getElementById('playbooksGrid').innerHTML = (sp.playbook_notes||[]).map(pb => `<div class="issue-card">
    <div class="row between">
      <strong>${esc(pb.title)}</strong>
      <span class="pill ${pb.apply_to_all?'green':''}">${pb.apply_to_all?'全员生效':'按需使用'}</span>
    </div>
    <div class="muted">${esc(pb.when_to_use || pb.summary || '')}</div>
  </div>`).join('') || '<div class="muted">还没有沉淀的团队经验，验收通过后可一键存为全员规范。</div>';

  document.getElementById('agentsGrid').innerHTML = (sp.agents||[]).map(a => `<div class="issue-card">
    <div class="row between">
      <strong>${esc(friendlyAgent(a.id, a.display_name))}</strong>
      <span class="pill ${a.status==='busy'?'accent':(a.status==='idle'?'green':'')}">${a.status==='busy'?'推进中':(a.status==='idle'?'待命中':'未就绪')}</span>
    </div>
    <div class="muted">${esc(a.display_name)} · 同时处理 ${a.active_runs}/${a.max_concurrent}</div>
  </div>`).join('') || '<div class="muted">暂无在线助理</div>';
}
init();
</script>
</body>
</html>
"##;
