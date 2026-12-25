'use strict';
// Everything from the server is put on the page as text, never as HTML.
const main = document.getElementById('main'), notice = document.getElementById('notice'), out = document.getElementById('signout');
const KEY = 'kochukunj.session';
let config, session = sessionStorage.getItem(KEY), servers = [], shown = '', timer, noticeTimer;
const open = {}; // server id -> { kind: 'pair' | 'key' | 'delete', data }

function el(tag, props = {}, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) k.startsWith('on') ? e.addEventListener(k.slice(2), v) : k in e ? (e[k] = v) : e.setAttribute(k, v);
  e.append(...kids.filter((k) => k !== null && k !== undefined));
  return e;
}
function say(text) {
  notice.textContent = text; notice.hidden = false;
  clearTimeout(noticeTimer); noticeTimer = setTimeout(() => { notice.hidden = true; }, 7000);
}
async function call(method, url, body, auth = true) {
  let r;
  try {
    r = await fetch(url, { method, headers: { ...(body ? { 'content-type': 'application/json' } : {}), ...(auth ? { authorization: 'Bearer ' + session } : {}) }, body: body ? JSON.stringify(body) : undefined });
  } catch { throw new Error('Cannot reach the server. Check your connection.'); }
  const text = await r.text();
  if (r.status === 401 && auth) { signOut(); throw new Error('Sign in again.'); }
  if (!r.ok) throw new Error(text || 'Something went wrong (' + r.status + ').');
  try { return JSON.parse(text); } catch { return null; }
}
// Runs a click or submit, with its button off while it works.
const act = (fn) => async (ev) => {
  ev.preventDefault();
  const b = ev.submitter || ev.currentTarget;
  b.disabled = true;
  try { await fn(ev); } catch (e) { say(e.message); } finally { b.disabled = false; }
};
const field = (label, input) => el('label', {}, el('span', {}, label), input);
const date = (s) => new Date(s * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'long', year: 'numeric' });

function signOut() { sessionStorage.removeItem(KEY); session = null; servers = []; clearTimeout(timer); signIn(); }
out.addEventListener('click', signOut);

function signIn(email) {
  out.hidden = true;
  const input = email
    ? el('input', { inputMode: 'numeric', autocomplete: 'one-time-code', required: true, maxLength: 6 })
    : el('input', { type: 'email', autocomplete: 'email', required: true });
  const send = act(async () => {
    if (!email) {
      await call('POST', config.account_url + '/v1/auth/email/start', { email: input.value.trim() }, false);
      return signIn(input.value.trim());
    }
    session = (await call('POST', config.account_url + '/v1/auth/email/verify', { email, code: input.value.trim() }, false)).session;
    sessionStorage.setItem(KEY, session);
    await load();
  });
  main.replaceChildren(
    el('h1', {}, 'Your agents, on a server that is always reachable'),
    el('p', { className: 'dim' }, 'Rent a private KochuKunj server and control it from your phone.'),
    el('form', { className: 'card', onsubmit: send },
      field(email ? 'Code we sent to ' + email : 'Email', input),
      el('div', { className: 'row' }, el('button', { className: 'go' }, email ? 'Sign in' : 'Send me a code'),
        email ? el('button', { type: 'button', className: 'quiet', onclick: () => signIn() }, 'Use another email') : null)));
  input.focus();
}

function status(s) {
  if (s.state === 'deleting') return 'Being deleted';
  if (s.billing === 'awaiting') return 'Waiting for payment';
  if (s.billing === 'suspended') return 'Stopped';
  return { new: 'Starting', starting: 'Starting', running: 'Running', asleep: 'Asleep', restoring: 'Being restored from a backup', error: 'Having trouble' }[s.state] || s.state;
}

function card(s) {
  const id = '/v1/servers/' + s.id, paid = s.billing === 'active' || s.billing === 'past_due', panel = open[s.id];
  const lines = [], buttons = [];
  const pay = act(async () => { location.href = (await call('POST', id + '/checkout')).url; });
  const bill = act(async () => { location.href = (await call('POST', id + '/billing')).url; });
  const toggle = (kind, data) => () => { if (panel && panel.kind === kind) delete open[s.id]; else open[s.id] = { kind, data }; draw(true); };
  if (s.billing === 'awaiting' && !config.payments) lines.push(el('p', {}, 'Payments are coming soon.'));
  else if (s.billing === 'awaiting') { lines.push(el('p', {}, 'Finish the payment to start this server.')); buttons.push(el('button', { className: 'go', onclick: pay }, 'Pay')); }
  if (s.billing === 'past_due') lines.push(el('p', { className: 'err' }, 'The last payment failed. Update your card under Billing to keep the server.'));
  if (s.billing === 'suspended') {
    lines.push(el('p', { className: 'err' }, 'This server has ended. The data is deleted on ' + date(s.delete_at) + '.'));
    if (s.can_renew && config.payments) buttons.push(el('button', { className: 'go', onclick: pay }, 'Subscribe again'));
  }
  if (paid && s.ends_at) lines.push(el('p', {}, 'Cancelled. It stops on ' + date(s.ends_at) + '.'));
  if (s.error) lines.push(el('p', { className: 'err' }, s.error));
  if (paid && s.state === 'asleep') lines.push(el('p', { className: 'dim' }, 'It starts by itself when your phone connects or a scheduled task is due.'));
  if (paid) {
    if (s.state === 'asleep') buttons.push(el('button', { onclick: act(async () => { await call('POST', id + '/wake'); await load(); }) }, 'Start now'));
    if (s.ready) {
      buttons.push(el('button', { className: 'go', onclick: act(async () => { open[s.id] = { kind: 'pair', data: await call('POST', id + '/pair') }; draw(true); }) }, 'Pair a phone'));
      buttons.push(el('button', { onclick: toggle('key') }, 'Add a model key'));
    }
  }
  if (s.has_billing) buttons.push(el('button', { onclick: bill }, 'Billing'));
  if (s.state !== 'deleting') buttons.push(el('button', { className: 'quiet bad', onclick: toggle('delete') }, 'Delete'));
  return el('section', {}, el('div', { className: 'top' }, el('h2', {}, s.name), el('span', { className: 'dim' }, s.plan + ' · ' + status(s))), ...lines,
    el('div', { className: 'row' }, ...buttons), panel ? extra(s, id, panel) : null);
}

function extra(s, id, panel) {
  const close = () => { delete open[s.id]; draw(true); };
  if (panel.kind === 'pair') return el('div', {}, el('p', {}, 'Scan this with the KochuKunj app. The code works once, for two minutes.'),
    el('img', { className: 'qr', alt: 'Pairing code', src: 'data:image/svg+xml,' + encodeURIComponent(panel.data.svg) }),
    el('p', { className: 'dim link' }, 'On this phone already? ', el('a', { href: panel.data.url }, 'Open the app')), el('button', { onclick: close }, 'Done'));
  if (panel.kind === 'key') {
    const names = { anthropic: 'Anthropic', openai: 'OpenAI', gemini: 'Google Gemini', openrouter: 'OpenRouter', groq: 'Groq', mistral: 'Mistral', deepseek: 'DeepSeek', xai: 'xAI', together: 'Together AI' };
    const provider = el('select', {}, ...Object.entries(names).map(([v, n]) => el('option', { value: v }, n)));
    const key = el('input', { type: 'password', autocomplete: 'off', required: true });
    return el('form', { onsubmit: act(async () => { await call('POST', id + '/key', { provider: provider.value, key: key.value }); say('Saved. Your agent is ready to chat.'); close(); }) },
      field('Provider', provider), field('API key', key), el('p', { className: 'dim' }, 'It is kept in your server’s own encrypted vault. The provider bills you for what your agents use.'),
      el('div', { className: 'row' }, el('button', { className: 'go' }, 'Save key'), el('button', { type: 'button', onclick: close }, 'Cancel')));
  }
  const name = el('input', { required: true, autocomplete: 'off' });
  return el('form', { onsubmit: act(async () => { await call('DELETE', id, { name: name.value }); delete open[s.id]; await load(); }) },
    el('p', {}, 'This ends ' + (s.has_billing ? 'the subscription' : 'the server') + ' now and erases every agent, chat and file on the server. It cannot be undone.'),
    field('Type “' + s.name + '” to confirm', name),
    el('div', { className: 'row' }, el('button', { className: 'bad' }, 'Delete for good'), el('button', { type: 'button', onclick: close }, 'Keep it')));
}

const specs = (p) => el('span', {}, el('b', {}, p.name), ' ', el('span', { className: 'dim' }, p.cpus + ' CPU · ' + p.memory_mb / 1024 + ' GB memory · ' + p.disk_gb + ' GB disk'));

function soon() {
  return el('section', { id: 'soon' }, el('h2', {}, 'New server'), ...config.plans.map((p) => el('div', { className: 'plan' }, specs(p), el('b', {}, p.price))),
    el('p', {}, config.contact ? 'Payments are coming soon. Until then, contact us and we will set up a server for you.' : 'Payments are coming soon.'),
    config.contact ? el('div', { className: 'row' }, el('a', { className: 'go', href: config.contact }, 'Contact us')) : null);
}

function buy() {
  if (!config.payments) return soon();
  const name = el('input', { required: true, maxLength: 40, value: 'My server' });
  const plans = config.plans.map((p, i) => el('label', { className: 'plan' }, el('input', { type: 'radio', name: 'plan', value: p.id, checked: i === 0 }), specs(p), el('b', {}, p.price)));
  return el('form', { className: 'card', onsubmit: act(async (ev) => {
    location.href = (await call('POST', '/v1/servers', { name: name.value, plan: new FormData(ev.target).get('plan') })).url;
  }) }, el('h2', {}, 'New server'), field('Name', name), el('fieldset', { 'aria-label': 'Plan' }, ...plans),
    el('p', { className: 'dim' }, 'It sleeps after ' + config.idle_minutes + ' minutes without use and wakes when you need it.'),
    el('div', { className: 'row' }, el('button', { className: 'go' }, 'Continue to payment')));
}

// Redraws only when something changed, so a refresh never clears what someone is typing.
function draw(force) {
  const now = JSON.stringify(servers);
  if (!force && (now === shown || Object.keys(open).length || main.contains(document.activeElement) && document.activeElement.tagName === 'INPUT')) return;
  shown = now;
  main.replaceChildren(el('h1', {}, 'Your servers'), ...servers.map(card), buy());
}
async function load() {
  clearTimeout(timer);
  servers = await call('GET', '/v1/servers');
  out.hidden = false;
  draw(!main.querySelector('form.card h2, #soon'));
  timer = setTimeout(() => load().catch(() => { timer = setTimeout(() => load().catch(() => {}), 15000); }), 5000);
}

(async () => {
  try {
    config = await call('GET', '/v1/config', undefined, false);
    if (new URLSearchParams(location.search).has('paid')) { history.replaceState(null, '', '/'); say('Thank you. Your server is starting.'); }
    if (session) await load(); else signIn();
  } catch (e) { if (config && !session) signIn(); say(e.message); }
})();
