"use strict";
const one = selector => document.querySelector(selector);
const all = selector => Array.from(document.querySelectorAll(selector));
const dialog = one("dialog");
const input = dialog.querySelector("input");
const results = one("#results");
const menu = one(".menu");
const theme = one(".theme");

function toggleNav(open) {
  menu.setAttribute("aria-expanded", String(open));
  one("#navigation").classList.toggle("open", open);
}
menu.onclick = () => toggleNav(menu.getAttribute("aria-expanded") !== "true");
document.addEventListener("click", event => {
  if (!event.target.closest(".menu, #navigation")) toggleNav(false);
});
theme.onclick = () => {
  const root = document.documentElement;
  root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark";
  try { localStorage.setItem("elench-theme", root.dataset.theme); } catch {}
};

for (const button of all(".copy")) {
  button.onclick = async () => {
    const code = button.closest(".sample").querySelector("code");
    try {
      await navigator.clipboard.writeText(code.textContent);
      button.textContent = "Copied";
    } catch {
      window.getSelection().selectAllChildren(code);
      button.textContent = "Selected";
    }
    setTimeout(() => { button.textContent = "Copy"; }, 1800);
  };
}

const headings = all("article > h2, article > h3");
const links = all("aside a");
headings.forEach(h => {
  const a = document.createElement("a");
  a.setAttribute("aria-label", "Link to " + h.textContent);
  a.href = "#" + h.id;
  a.textContent = "#";
  h.append(a);
});
function markSection() {
  const current = headings.filter(h => h.getBoundingClientRect().top < 140).pop();
  links.forEach(link => link.classList.toggle("active", !!current && link.hash === "#" + current.id));
}
document.addEventListener("scroll", markSection, { passive: true });
markSection();

function findSections() {
  const terms = input.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
  const matches = [];
  for (const [url, page, title, body] of window.elenchIndex) {
    if (!terms.length && title !== page) continue;
    const text = (page + " " + title + " " + body).toLowerCase();
    if (!terms.every(t => text.includes(t))) continue;
    const score = terms.reduce((n,t) => n + (title.toLowerCase().includes(t) ? 4 : 0) +
      (page.toLowerCase().includes(t) ? 2 : 0), 0);
    const pos = terms.length ? body.toLowerCase().indexOf(terms[0]) : -1;
    const start = Math.max(0, pos - 32);
    const excerpt = pos < 0 ? "" : (start ? "…" : "") +
      body.slice(start, start + 130).trim() + (body.length > start + 130 ? "…" : "");
    matches.push({url, page, title, score, excerpt});
  }
  results.replaceChildren();
  for (const hit of matches.sort((a,b) => b.score - a.score).slice(0,20)) {
    const a = document.createElement("a");
    a.href = hit.url;
    a.textContent = hit.title;
    if (hit.page !== hit.title) {
      const small = document.createElement("small");
      small.textContent = hit.page;
      a.prepend(small);
    }
    if (hit.excerpt) {
      const snippet = document.createElement("small");
      snippet.textContent = hit.excerpt;
      a.append(snippet);
    }
    a.onclick = () => dialog.close();
    results.append(a);
  }
  if (!matches.length) results.textContent = "No matches. Try a shorter term.";
}
function search() {
  toggleNav(false);
  input.value = "";
  findSections();
  dialog.showModal();
  input.focus();
}
one(".find").onclick = search;
input.oninput = findSections;
dialog.addEventListener("click", e => { if (e.target === dialog) dialog.close(); });
document.addEventListener("keydown", e => {
  if (!dialog.open) {
    if (e.key === "Escape") toggleNav(false);
    if (e.key === "/" || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k")) {
      e.preventDefault();
      search();
    }
    return;
  }
  if (e.key === "Enter" && e.target === input) {
    e.preventDefault();
    results.querySelector("a")?.click();
  }
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    const items = [input, ...results.querySelectorAll("a")];
    const move = e.key === "ArrowDown" ? 1 : -1;
    items[(items.indexOf(e.target) + move + items.length) % items.length].focus();
  }
});
