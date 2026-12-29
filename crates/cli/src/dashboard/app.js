"use strict";

const PAGE = 50;
const $ = (id) => document.getElementById(id);

/** An element. A text child is always a text node: a memory can hold any text. */
function h(tag, props, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props || {})) {
    if (value == null || value === false) continue;
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...children.flat(Infinity).filter((child) => child != null && child !== false));
  return node;
}

async function get(path, params) {
  const reply = await fetch(`${path}?${new URLSearchParams(params)}`);
  const body = await reply.json();
  if (!reply.ok) throw Object.assign(new Error(body.error), { isAnswer: true });
  return body;
}

// Words

const WORDS = {
  model: { fact: ["fact", "facts"], conclusion: ["conclusion", "conclusions"], rule: ["rule", "rules"] },
  local: { fact: ["field", "fields"], conclusion: ["output", "outputs"], formula: ["formula", "formulas"], list: ["document", "documents"] },
};
const STATES = {
  current: "up to date", stale: "out of date", contradicted: "contradicted", no_value: "no value",
  replaced: "replaced", removed: "removed", retired: "retired", absent: "never set",
};
const HISTORY = ["replaced", "removed", "retired", "absent"];
let isLocal = false;

const words = () => (isLocal ? WORDS.local : WORDS.model);
const number = (n) => n.toLocaleString("en-US");
const noun = (kind, n) => (words()[kind] || [kind, `${kind}s`])[n === 1 ? 0 : 1];
const count = (n, kind) => `${number(n)} ${noun(kind, n)}`;
const upper = (text) => text[0].toUpperCase() + text.slice(1);

/** A caller can use a counter (1, 2, 3) as a time. A smaller number is not a date. */
const COUNTER = 100_000_000;
const ago = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
function age(seconds) {
  const past = seconds - Date.now() / 1000;
  for (const [unit, size] of [["year", 31536000], ["month", 2592000], ["day", 86400], ["hour", 3600], ["minute", 60]]) {
    if (Math.abs(past) >= size) return ago.format(Math.trunc(past / size), unit);
  }
  return "just now";
}

function when(seconds) {
  // A caller can give any number as a time.
  const date = new Date(seconds * 1000);
  if (seconds == null || seconds < COUNTER || Number.isNaN(date.getTime())) return null;
  return h("time", { datetime: date.toISOString(), title: date.toLocaleString(), "data-age": seconds }, age(seconds));
}

// Items

const shownItem = () => new URLSearchParams(location.hash.slice(1)).get("item");
const depth = () => (history.state && history.state.depth) || 0;

/** Back goes to the item before. `Close` goes back to the list in one step. */
const open = (id) => () => {
  history.pushState({ depth: depth() + 1 }, "", `#item=${id}`);
  report(drawItem());
};

/** Draws again and keeps the keyboard focus on the same item. */
function redraw(node, ...children) {
  const focused = node.contains(document.activeElement) ? document.activeElement.closest("[data-key]") : null;
  node.replaceChildren(...children.flat(Infinity).filter(Boolean));
  if (!focused) return;
  const same = [...node.querySelectorAll("[data-key]")].find((other) => other.dataset.key === focused.dataset.key);
  if (same) (same.tagName === "DETAILS" ? same.firstChild : same).focus({ preventScroll: true });
}

function row(item) {
  const side = [h("span", null, noun(item.kind, 1))];
  if (item.state !== "current") side.push(h("span", { class: "state", "data-state": item.state }, STATES[item.state]));
  else if (item.time != null) side.push(when(item.time));
  return h("li", null, h("button", { type: "button", class: "link", "data-key": item.id, onclick: open(item.id) },
    h("span", null, item.title && h("span", { class: "name" }, item.title), h("span", { class: "text" }, item.text)),
    h("span", { class: "side" }, side)));
}

function list(items, total) {
  const rest = total - items.length;
  return [h("ul", { class: "list" }, items.map(row)), rest > 0 && h("p", { class: "rest" }, `and ${number(rest)} more`)];
}

/** The fields of one document: a line for each record. One record has a line for each field. */
function table(name, items) {
  const records = Map.groupBy(items, (item) => item.cell[1]);
  const fields = [...new Set(items.map((item) => item.cell[2]))].sort();
  const cell = (record, field) => h("td", null, records.get(record).filter((item) => item.cell[2] === field).map((item) =>
    h("button", { type: "button", class: "link", "data-key": item.id, onclick: open(item.id) }, h("span", { class: "text" }, item.text),
      item.state !== "current" && h("span", { class: "state", "data-state": item.state }, STATES[item.state]))));
  const head = (scope) => (text) => h("th", { scope }, text);
  const names = [...records.keys()];
  const [columns, lines] = names.length === 1
    ? [names, fields.map((field) => [field, cell(names[0], field)])]
    : [fields, names.map((record) => [record, fields.map((field) => cell(record, field))])];
  return h("section", { class: "table" }, h("h3", null, name),
    h("div", null, h("table", { "aria-label": name },
      h("thead", null, h("tr", null, h("td"), columns.map(head("col")))),
      h("tbody", null, lines.map(([line, cells]) => h("tr", null, head("row")(line), cells))))));
}

/** The old value and the new value of one change. */
function swap({ old, new: next }) {
  const title = (old || next[0] || {}).title;
  if (old && next.length === 1 && next[0].text === old.text) {
    return h("div", { class: "swap" }, title && h("p", { class: "name" }, title),
      h("p", null, "The value changed and is now the same as before: "), h("ins", null, old.text));
  }
  const texts = [old, ...next].filter(Boolean).map((item) => item.text);
  const isShort = texts.every((text) => text.length <= 24);
  const link = (item) => h("button", { type: "button", class: "link", "data-key": item.id, onclick: open(item.id) }, item.text);
  return h("div", { class: isShort ? "swap short" : "swap" },
    title && h("p", { class: "name" }, title),
    old && h("del", { "aria-label": `Before: ${old.text}` }, link(old)),
    next.map((item) => h("ins", { "aria-label": `Now: ${item.text}` }, link(item))));
}

// Health

function sum(counts, kind, test) {
  return Object.entries(counts[kind] || {}).reduce((n, [state, value]) => n + (test(state) ? value : 0), 0);
}

function verdict(state) {
  const { status, overview } = state;
  if (!overview) {
    return {
      missing: ["No memory file yet.", "It appears here when your agent saves its first item."],
      empty: ["This memory is empty.", "It fills when your agent saves its first item."],
      locked: ["This memory is in use.", state.message],
    }[status] || ["This memory cannot be read.", state.message];
  }
  const { counts, changes, checks } = overview;
  const live = sum(counts, "conclusion", (s) => s !== "replaced");
  const good = sum(counts, "conclusion", (s) => s === "current");
  const check = checks > 0 ? `${checks === 1 ? "One thing is" : `${number(checks)} things are`} worth a check.` : "";
  const text = (...sentences) => sentences.filter(Boolean).join(" ");
  if (live === 0) return [`${upper(count(sum(counts, "fact", (s) => s === "current" || s === "stale"), "fact"))}, no ${noun("conclusion", 2)} yet.`, text(checks > 0 ? "" : "Nothing can be out of date.", check)];
  if (good === live) {
    const all = live === 1 ? `The one ${noun("conclusion", 1)} is` : `All ${count(live, "conclusion")} are`;
    return [`${all} up to date.`, text("No change waits for a rebuild.", check)];
  }
  const n = (s) => (counts.conclusion || {})[s] || 0;
  const parts = [["stale", "out of date"], ["contradicted", "contradicted by a newer fact"], ["no_value", "without a value"]].filter(([s]) => n(s));
  const why = n("stale") === live - good && changes > 0 && `${changes === 1 ? "One change" : `${number(changes)} changes`} caused this.`;
  const kept = !isLocal && "Elench keeps them out of the context.";
  const rebuild = n("stale") > 0 && (isLocal ? "Your agent must recompute before it uses them." : "Your agent must rebuild the ones that are out of date.");
  const again = n("contradicted") > 0 && "A rebuild does not repair a contradicted one: your agent must add a new conclusion.";
  return [`${number(live - good)} of ${count(live, "conclusion")} ${live - good === 1 ? "is" : "are"} ${parts.length === 1 ? parts[0][1] : "not usable"}.`,
    text(why, kept, rebuild, again, check)];
}

/** The old value and the new value of a source of a note. */
function source({ source: name, was, now, removed }) {
  const text = (value) => (typeof value === "string" ? value : JSON.stringify(value));
  const next = removed ? "no value" : now === undefined ? "out of date" : text(now);
  return h("div", { class: `${text(was)}${next}`.length <= 40 ? "swap short" : "swap" }, h("p", { class: "name" }, name),
    h("del", { "aria-label": `Before: ${text(was)}` }, text(was)), h("ins", { "aria-label": `Now: ${next}` }, next));
}

function problem({ type, cause, fact, items, count: n, numbers, changes: sources }) {
  const one = n === 1;
  if (type === "stale") {
    return h("article", { class: "problem" },
      h("h3", null, cause ? `A change made ${count(n, "conclusion")} out of date` : `${upper(count(n, "conclusion"))} ${one ? "waits" : "wait"} for a check`),
      cause ? swap(cause) : h("p", null, "No source is different now. A rebuild confirms the text."),
      list(items, n));
  }
  if (type === "contradicted") {
    return h("article", { class: "problem" },
      h("h3", null, `A newer fact contradicts ${count(n, "conclusion")}`),
      h("div", { class: "swap" }, h("ins", null, h("button", { type: "button", class: "link", onclick: open(fact.id) }, fact.text))),
      list(items, n));
  }
  if (type === "no_value") {
    return h("article", { class: "problem" }, h("h3", null, `${upper(count(n, "conclusion"))} ${one ? "has" : "have"} no value`),
      h("p", null, "A formula needs a field that is absent."), list(items, n));
  }
  if (type === "note") {
    return h("article", { class: "problem", "data-tone": "check" }, h("h3", null, "The source of a note changed"),
      sources.map(source), h("p", null, "Ask your agent to compare the note with the new value and to save it again."), list(items, n));
  }
  if (type === "conflict") {
    return h("article", { class: "problem", "data-tone": "check" }, h("h3", null, "Two facts disagree"),
      h("p", null, "Elench uses one of them at a time. Tell your agent which one is correct."), list(items, n));
  }
  return h("article", { class: "problem", "data-tone": "check" },
    h("h3", null, `${numbers.length === 1 ? "A number" : "Numbers"} with no source: ${numbers.join(", ")}`),
    h("p", null, "This can be a correct sum, or an invented value."), list(items, n));
}

function drawHealth(state) {
  const { overview } = state;
  const [title, text] = verdict(state);
  $("verdict").replaceChildren(h("h1", null, title), h("p", null, text));
  $("store").textContent = $("store").title = state.store;
  document.title = overview ? `${title} Elench` : "Elench memory";
  const live = { ready: `Live, generation ${state.generation}`, empty: "Live", missing: "Waiting for the file", locked: "In use", error: "Cannot read" }[state.status];
  $("live").dataset.state = state.status === "empty" ? "ready" : state.status;
  if ($("live").textContent !== live) $("live").textContent = live;
  $("age").replaceChildren((state.status === "ready" && when(state.time)) || "");
  const isOld = overview && state.status !== "ready";
  $("notice").hidden = !isOld;
  $("notice").textContent = isOld ? `${state.message} This page shows generation ${state.generation}.` : "";
  $("columns").hidden = $("browse").hidden = !overview;
  if (!overview) return $("counts").replaceChildren();

  const { attention, attention_total: total } = overview;
  redraw($("attention"), total ? attention.map(problem) : h("p", { class: "quiet" }, "Nothing."),
    total > attention.length && h("p", { class: "rest" }, `and ${number(total - attention.length)} more`));
  drawCounts(overview.counts);
  drawFilters();
}

function drawCounts(counts) {
  const groups = Object.keys(words()).map((kind) => [kind, "", sum(counts, kind, (s) => !HISTORY.includes(s))]);
  for (const state of Object.keys(STATES).filter((state) => state !== "current" && state !== "absent")) {
    groups.push(["", state, Object.keys(counts).reduce((n, kind) => n + sum(counts, kind, (s) => s === state), 0)]);
  }
  redraw($("counts"), groups.filter(([, , n]) => n > 0).map(([kind, state, n]) => h("button", {
    type: "button", "data-key": `${kind}/${state}`, "data-kind": kind, "data-state": state, "data-tone": state && !HISTORY.includes(state) && "warn",
    onclick() {
      const isOn = $("kind").value === kind && $("state").value === state;
      [$("kind").value, $("state").value, $("query").value] = isOn ? ["", "", ""] : [kind, state, ""];
      search();
      $("browse").scrollIntoView({ behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
    },
  }, h("b", null, number(n)), kind ? noun(kind, n) : STATES[state])));
  markCounts();
}

function markCounts() {
  for (const button of $("counts").children) {
    const isOn = !$("query").value && button.dataset.kind === $("kind").value && button.dataset.state === $("state").value;
    button.setAttribute("aria-pressed", isOn);
  }
}

function drawFilters() {
  const fill = (select, options) => {
    const { value } = select;
    select.replaceChildren(...options.map(([key, text]) => h("option", { value: key }, text)));
    select.value = options.some(([key]) => key === value) ? value : "";
  };
  fill($("kind"), [["", isLocal ? "Fields and outputs" : "All types"], ...Object.entries(words()).map(([kind, [, many]]) => [kind, upper(many)])]);
  fill($("state"), [["", "In use now"], ...Object.entries(STATES).map(([state, text]) => [state, upper(text)])]);
}

// Changes

const EVENTS = {
  replaced: (n, kind) => `${count(n, kind)} changed`,
  added: (n, kind) => `${count(n, kind)} added`,
  stale: (n, kind) => `${count(n, kind)} went out of date`,
  contradicted: (n, kind) => `${count(n, kind)} contradicted`,
  rebuilt: (n, kind) => `${count(n, kind)} rebuilt with a new value`,
  confirmed: (n, kind) => `${count(n, kind)} confirmed with no change`,
  retired: (n, kind) => `${count(n, kind)} retired`,
  scored: (n, kind) => `${count(n, kind)} got a new score`,
};

function event({ type, kind, count: n, items }) {
  const isSwap = type === "replaced" || type === "rebuilt";
  const shown = isSwap ? items.map(swap) : [h("ul", { class: "list" }, items.map(row))];
  const rest = n - items.length;
  return h("details", { open: isSwap && n <= 2 }, h("summary", null, upper(EVENTS[type](n, kind))), shown,
    rest > 0 && h("p", { class: "rest" }, `and ${number(rest)} more`));
}

let changes = [];
let newest = null;
let page = 0;

async function loadHistory(isOlder) {
  const mine = ++page;
  let found;
  $("older").disabled = true;
  try {
    const last = changes[changes.length - 1];
    found = await get("/api/history", isOlder ? { before: last.generation } : { limit: Math.max(10, changes.length) });
  } catch (error) {
    if (error.isAnswer && !changes.length) $("history").replaceChildren(h("li", { class: "quiet" }, error.message));
    throw error;
  } finally {
    if (mine === page) $("older").disabled = false;
  }
  // A slow answer must not replace or repeat the newer one.
  if (mine !== page) return;
  changes = isOlder ? changes.concat(found.entries) : found.entries;
  const order = Object.keys(EVENTS);
  const wasOpen = new Set([...$("history").querySelectorAll("details[open]")].map((node) => node.dataset.key));
  const known = new Set([...$("history").querySelectorAll("details")].map((node) => node.dataset.key));
  redraw($("history"), changes.map((change) => {
    const events = change.events.sort((a, b) => order.indexOf(a.type) - order.indexOf(b.type)).map((entry) => {
      const node = event(entry);
      node.dataset.key = `${change.generation}-${entry.type}-${entry.kind}`;
      if (known.has(node.dataset.key)) node.open = wasOpen.has(node.dataset.key);
      return node;
    });
    const isFresh = newest != null && change.generation > newest;
    return h("li", { "data-head": change.is_head, "data-undone": change.is_undone, class: isFresh && "fresh" },
      h("h3", null, `Generation ${change.generation}`, h("span", null, when(change.time) && ", ", when(change.time),
        change.is_head && ", in use now", change.is_undone && ", rolled back")),
      events.length ? events : h("p", { class: "quiet" }, "No visible change"));
  }));
  newest = changes.length ? changes[0].generation : null;
  $("older").hidden = !found.more;
}

// Search

let limit = PAGE;
let turn = 0;

async function loadItems() {
  const mine = ++turn;
  const found = await get("/api/items", { q: $("query").value, kind: $("kind").value, state: $("state").value, limit });
  // A slow answer to an old question must not replace the new one.
  if (mine !== turn) return;
  $("found").textContent = found.total ? `${number(found.total)} found` : "Nothing found. Use fewer words or a different filter.";
  const others = found.items.filter((item) => !item.cell);
  const documents = Map.groupBy(found.items.filter((item) => item.cell), (item) => item.cell[0]);
  redraw($("items"), others.length > 0 && h("ul", { class: "list" }, others.map(row)), [...documents].map(([name, items]) => table(name, items)));
  $("more").hidden = found.items.length >= found.total || limit >= 1000;
  markCounts();
}

function search() {
  limit = PAGE;
  return report(loadItems());
}

// One item

let drawn = "";

async function drawItem() {
  const id = shownItem();
  const panel = $("detail");
  if (!id) return panel.close();
  let content;
  try {
    const item = await get("/api/item", { id });
    // The person closed the panel or went to a different item during the read.
    if (shownItem() !== id) return;
    const text = JSON.stringify(item);
    if (panel.open && drawn === text) return;
    drawn = text;
    const block = (title, items, total = items.length) => items.length > 0 && [h("h3", null, title), list(items, total)];
    const isRule = item.kind === "rule";
    content = [
      item.title && h("p", { class: "name" }, item.title),
      h("p", { class: "full" }, item.text),
      item.causes && [h("h3", null, "Why it is out of date"),
        item.causes.length ? item.causes.map(swap) : h("p", { class: "quiet" }, "No source is different now. A rebuild confirms it."),
        item.cause_count > item.causes.length && h("p", { class: "rest" }, `and ${number(item.cause_count - item.causes.length)} more`)],
      item.contradicted_by && block("A newer fact contradicts it", [item.contradicted_by]),
      block("Newer version", item.newer),
      block(`Built from ${number(item.source_count)}`, item.sources, item.source_count),
      block(`Used by ${number(item.user_count)}`, item.users, item.user_count),
      block("Disagrees with", item.conflicts),
      block("Earlier versions", item.earlier),
      h("h3", null, "Details"),
      h("dl", null,
        [["State", STATES[item.state]], ["Source", item.source], ["Trust", item.trust], ["Time", when(item.time)],
          ["Trials", isRule ? item.trials : null], ["Mean score", isRule && item.trials ? item.mean.toFixed(2) : null], ["ID", item.id]]
          .filter(([, value]) => value != null).map(([name, value]) => [h("dt", null, name), h("dd", null, String(value.nodeType ? "" : value), value.nodeType ? value : null)])),
    ];
    content.title = upper(noun(item.kind, 1));
  } catch (error) {
    if (shownItem() !== id) return;
    drawn = "";
    content = [h("p", null, error.isAnswer ? upper(error.message) : "Start it again with `elench dashboard`.")];
    content.title = error.isAnswer ? "Cannot show this item" : "The dashboard stopped";
  }
  const isNew = panel.dataset.item !== id || !panel.open;
  panel.dataset.item = id;
  const close = h("button", { type: "button", "data-key": "close", onclick: () => panel.close() }, "Close");
  redraw(panel, h("div", { class: "top" }, h("h2", { id: "detail-title" }, content.title), close), content);
  if (!panel.open) panel.showModal();
  if (isNew) {
    panel.scrollTop = 0;
    close.focus({ preventScroll: true });
  }
}

// Life of the page

function report(work) {
  return work.catch((error) => {
    if (error.isAnswer) return;
    $("live").dataset.state = "off";
    $("live").textContent = "The dashboard stopped";
    $("age").replaceChildren();
  });
}

let version = "";
async function poll() {
  const state = await get("/api/state", { version });
  if (state.version === version) {
    if ($("live").dataset.state === "off") version = "";
    return;
  }
  if (state.overview) isLocal = state.overview.local;
  drawHealth(state);
  version = state.version;
  if (!state.overview) return;
  const isOpen = $("detail").open;
  await Promise.all([loadItems(), loadHistory(false), isOpen && drawItem()].map((work) => report(Promise.resolve(work))));
}

async function run() {
  if (!document.hidden) await report(poll());
  setTimeout(run, 2000);
}

let typing;
$("search").addEventListener("submit", (event) => { event.preventDefault(); search(); });
$("query").addEventListener("input", () => { clearTimeout(typing); typing = setTimeout(search, 150); });
$("kind").addEventListener("change", search);
$("state").addEventListener("change", search);
$("more").addEventListener("click", () => { limit += PAGE * 2; report(loadItems()); });
$("older").addEventListener("click", () => report(loadHistory(true)));
$("detail").addEventListener("close", () => {
  if (!shownItem()) return;
  if (depth()) history.go(-depth());
  else history.replaceState(null, "", location.pathname);
});
// A text selection can start in the panel and end outside of it. That is not a click outside.
let isOutside = false;
const outside = (event) => event.target === $("detail") && event.offsetX < 0;
$("detail").addEventListener("pointerdown", (event) => { isOutside = outside(event); });
$("detail").addEventListener("click", (event) => { if (isOutside && outside(event)) $("detail").close(); });
addEventListener("popstate", () => report(drawItem()));
setInterval(() => {
  for (const node of document.querySelectorAll("[data-age]")) {
    const text = age(node.dataset.age);
    if (node.textContent !== text) node.textContent = text;
  }
}, 30000);

let theme = null;
try { theme = localStorage.getItem("elench-theme"); } catch { /* The browser permits no storage. */ }
if (theme) document.documentElement.dataset.theme = theme;
$("theme").addEventListener("click", () => {
  const isDark = theme ? theme === "dark" : matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme = theme = isDark ? "light" : "dark";
  try { localStorage.setItem("elench-theme", theme); } catch { /* The choice is for this visit only. */ }
});

run().then(() => { if (location.hash) report(drawItem()); });
