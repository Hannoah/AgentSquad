import { openVault, parseLink, download, Expired, NotVault, WrongPassword } from './vault.js';

const icon = p => `<svg viewBox="0 0 24 24" aria-hidden="true">${p}</svg>`;
const EYE = icon('<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/>');
const EYE_OFF = icon('<path d="M10 5.2A10 10 0 0 1 12 5c6.5 0 10 7 10 7a17 17 0 0 1-3 3.8M6.6 6.6C3.7 8.4 2 12 2 12s3.5 7 10 7a10 10 0 0 0 5.4-1.6M3 3l18 18"/>');
const COPY = icon('<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1"/>');
const DONE = icon('<path d="M4 12l5 5L20 6"/>');
const $ = id => document.getElementById(id);
const list = $('list'), q = $('q'), status = $('status');
let data = [];
// A phone link fetches the file itself: only the password is left to type.
const link = parseLink(location.hash);
$('file').hidden = !!link;
addEventListener('hashchange', () => location.reload());
const shown = new Set();

function button(label, svg, onClick) {
  const b = document.createElement('button');
  b.type = 'button'; b.innerHTML = svg; b.title = label; b.setAttribute('aria-label', label);
  b.addEventListener('click', () => onClick(b));
  return b;
}
function draw() {
  list.textContent = '';
  const hits = data.filter(([name]) => name.toLowerCase().includes(q.value.trim().toLowerCase()));
  for (const [name, value] of hits) {
    const li = document.createElement('li'), text = document.createElement('div');
    const n = document.createElement('div'), v = document.createElement('div');
    text.className = 'text'; n.className = 'name'; v.className = 'value';
    n.textContent = name;
    v.textContent = shown.has(name) ? value : '••••••••••••';
    text.append(n, v);
    li.append(
      text,
      button(name + (shown.has(name) ? ' 숨기기' : ' 보기'), shown.has(name) ? EYE_OFF : EYE, () => {
        shown.has(name) ? shown.delete(name) : shown.add(name);
        draw();
      }),
      button(name + ' 복사', COPY, async b => {
        try {
          await navigator.clipboard.writeText(value);
          b.innerHTML = DONE;
          status.textContent = name + ' 복사했어요';
          setTimeout(() => { b.innerHTML = COPY; status.textContent = ''; }, 1500);
        } catch {
          shown.add(name); draw();
          status.textContent = '복사하지 못했어요. 값을 길게 눌러 복사하세요.';
        }
      })
    );
    list.append(li);
  }
  if (!hits.length) list.textContent = data.length ? '찾는 이름이 없어요.' : '저장된 비밀값이 없어요.';
}
q.addEventListener('input', draw);
// Hide everything when the app goes to the background.
document.addEventListener('visibilitychange', () => { if (document.hidden) { shown.clear(); draw(); } });
// Leaving the page forgets what was opened.
addEventListener('pagehide', () => {
  data = []; shown.clear(); q.value = ''; list.textContent = '';
  $('password').value = '';
  $('secrets').hidden = true;
  $('open').hidden = false;
});

// Disabled in the HTML until the scripts are here.
$('go').disabled = false;
$('open').addEventListener('submit', async event => {
  event.preventDefault();
  const file = $('file').files[0];
  if (!link && !file) { status.textContent = '파일을 먼저 골라 주세요.'; return; }
  $('go').disabled = true;
  status.textContent = '여는 중…';
  try {
    const bytes = link ? await download(link, fetch.bind(window))
      : new Uint8Array(await file.arrayBuffer());
    data = await openVault(bytes, $('password').value, hashwasm.argon2id);
    $('password').value = '';
    $('open').hidden = true;
    $('secrets').hidden = false;
    status.textContent = data.length + '개를 열었어요.';
    draw();
  } catch (e) {
    status.textContent = e instanceof Expired ? '링크가 만료됐어요. PC에서 squad secret phone을 다시 실행해 주세요.'
      : e instanceof NotVault ? 'squad 비밀값 파일이 아니거나, 더 새 버전의 파일이에요.'
      : e instanceof WrongPassword ? '비밀번호가 틀렸거나 파일이 손상됐어요.'
      : '열지 못했어요: ' + e.message;
  } finally {
    $('go').disabled = false;
  }
});
