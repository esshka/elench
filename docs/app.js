// Theme, and every number on the page from data/results.json.
(function () {
  "use strict";

  function $(sel, root) { return (root || document).querySelector(sel); }
  function $$(sel, root) { return Array.prototype.slice.call((root || document).querySelectorAll(sel)); }
  function esc(s) { return String(s).replace(/[&<>"]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]; }); }
  function fmt(n, digits) { return n == null ? "–" : Number(n).toLocaleString("en-US", { maximumFractionDigits: digits == null ? 0 : digits, minimumFractionDigits: digits || 0 }); }
  function signed(n, digits) { return (n >= 0 ? "+" : "−") + fmt(Math.abs(n), digits); }

  var LABELS = {
    "full": "Full history",
    "rag-facts-only": "RAG, facts only",
    "rag": "RAG",
    "elench": "Elench",
    "rag-k5": "RAG, 5 facts",
    "elench-k5": "Elench, 5",
    "elench-history-k5": "Elench + history, 5",
    "rag-k10": "RAG, 10 facts",
    "elench-k10": "Elench, 10",
    "elench-history-k10": "Elench + history, 10",
    "no-rules": "No rules",
    "elench-full": "Elench, all rules",
    "ace-style": "No gate"
  };
  function name(arm) { return LABELS[arm] || arm; }
  function isElench(arm) { return /^elench/.test(arm); }

  // Status tags: a gain, a null result, and the limits are not the same thing.
  var TAGS = {
    gain: ["state-ok", "GAIN"],
    pass: ["state-ok", "PASS"],
    fail: ["state-drop", "FAIL"],
    null: ["state-null", "NULL RESULT"],
    eng: ["state-keep", "ENGINEERING"],
    limit: ["state-warn", "LIMIT"],
    small: ["state-warn", "SMALL SUITE"]
  };
  function tag(key) { return '<span class="state ' + TAGS[key][0] + '">' + TAGS[key][1] + "</span>"; }

  function initTheme() {
    var button = $("[data-theme-toggle]");
    function label() {
      var dark = document.documentElement.dataset.theme === "dark";
      button.setAttribute("aria-label", dark ? "Use light theme" : "Use dark theme");
    }
    button.addEventListener("click", function () {
      var next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
      document.documentElement.dataset.theme = next;
      try { localStorage.setItem("elench-theme", next); } catch (e) { /* private mode: the choice is not kept */ }
      label();
    });
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", function (e) {
      var saved = null;
      try { saved = localStorage.getItem("elench-theme"); } catch (err) { /* no storage */ }
      if (!saved) { document.documentElement.dataset.theme = e.matches ? "dark" : "light"; label(); }
    });
    label();
  }

  function initRepo(url) {
    if (!url) return;
    $$("[data-repo-link]").forEach(function (a) {
      a.href = url;
      a.removeAttribute("aria-disabled");
      a.removeAttribute("title");
    });
  }

  function fill(key, html) {
    var node = $('[data-fill="' + key + '"]');
    if (node) node.innerHTML = html;
  }

  function arm(rows, key) { return rows.filter(function (r) { return r.arm === key; })[0]; }

  // A horizontal bar chart with quarter gridlines and a direct value label at each bar end.
  // rows: {label, value, text, tone: "hi" | "ink" | ""}. max: the value of the full scale.
  function chart(title, rows, max, scaleText) {
    var W = 360, labelW = 136, valueW = 60, rowH = 26, top = 4, axis = 16;
    var plotW = W - labelW - valueW;
    var H = top + rows.length * rowH + axis;
    max = max || Math.max.apply(null, rows.map(function (r) { return r.value; }).concat([1e-9]));
    var svg = '<svg viewBox="0 0 ' + W + " " + H + '" role="img" aria-label="' + esc(title + ": " +
      rows.map(function (r) { return r.label + " " + r.text; }).join(", ")) + '">';
    [0, 0.25, 0.5, 0.75, 1].forEach(function (q) {
      var x = (labelW + q * plotW).toFixed(1);
      svg += '<line class="gl' + (q === 0 ? " zero" : "") + '" x1="' + x + '" x2="' + x + '" y1="' + top + '" y2="' + (H - axis + 2) + '"/>';
    });
    svg += '<text class="tick" x="' + labelW + '" y="' + (H - 3) + '">0</text>' +
      '<text class="tick" x="' + (labelW + plotW) + '" y="' + (H - 3) + '" text-anchor="end">' + esc(scaleText || fmt(max)) + "</text>";
    rows.forEach(function (r, i) {
      var y = top + i * rowH;
      var w = r.value > 0 ? Math.max(2, (r.value / max) * plotW) : 0;
      var hi = r.tone === "hi";
      svg += '<text x="0" y="' + (y + 15) + '" class="lbl' + (hi ? " hi" : "") + '">' + esc(r.label) + "</text>" +
        '<rect x="' + labelW + '" y="' + (y + 6) + '" width="' + w.toFixed(1) + '" height="12" class="bar ' + (r.tone || "") + '"/>' +
        '<text x="' + (labelW + w + 5).toFixed(1) + '" y="' + (y + 16) + '" class="val' + (hi ? " hi" : "") + '">' + esc(r.text) + "</text>";
    });
    return '<figure class="chart"><h4>' + esc(title) + "</h4>" + svg + "</svg></figure>";
  }

  function tone(a) { return isElench(a) ? "hi" : a === "no-rules" || a === "full" ? "ink" : ""; }

  function bars(title, rows, value, text, max, scaleText) {
    return chart(title, rows.map(function (r) {
      return { label: name(r.arm), value: value(r), text: text(r), tone: tone(r.arm) };
    }), max, scaleText);
  }

  function facts(key, items) {
    $('[data-facts="' + key + '"]').innerHTML = items.map(function (it) {
      return "<div><dt>" + it[0] + "</dt><dd>" + it[1] + "</dd></div>";
    }).join("");
  }

  function findings(key, items) {
    $('[data-findings="' + key + '"]').innerHTML = items.map(function (it) {
      return "<li>" + tag(it[0]) + "<span>" + it[1] + "</span></li>";
    }).join("");
  }

  function renderLedger(d) {
    var m = d.measured_elsewhere;
    fill("status", fmt(d.rust_tests.offline) + " offline tests");
    fill("ledger.lock", fmt(m.lock_ms_after.value, 1) + " ms");
    fill("ledger.lockNote", "graph of " + fmt(m.lock_graph.facts) + " facts; " + fmt(m.lock_ms_before.value, 1) + " ms before");
    if (d.drm) {
      var e = arm(d.drm.arms, "elench").DerivedUpdate, r = arm(d.drm.arms, "rag").DerivedUpdate;
      fill("ledger.drm", e.correct + "/" + e.total + " <small>vs</small> " + r.correct + "/" + r.total);
      fill("ledger.drmNote", "Elench vs RAG, " + d.drm.distractors + " distractor facts");
    }
    if (d.race_test) {
      var ace = arm(d.race_test.arms, "ace-style").playbook_tokens;
      var gated = [arm(d.race_test.arms, "elench-full").playbook_tokens, arm(d.race_test.arms, "elench").playbook_tokens];
      fill("ledger.race", Math.round(ace / gated[0]) + "–" + Math.round(ace / gated[1]) + "× smaller");
      fill("ledger.raceNote", "than with no gate; no accuracy gain");
    }
    if (d.gdvbench) {
      var gdv = d.gdvbench.pairs["elench minus no-rules"];
      fill("ledger.gdv", signed(gdv.mean, 3));
      fill("ledger.gdvNote", "Jaccard, rules vs no rules; " + gdv.n + " test inputs");
    }
  }

  function renderFailure(d) {
    if (!d.race_test) return;
    var rows = d.race_test.arms;
    ["ace-style", "elench"].forEach(function (key) {
      var a = arm(rows, key);
      $('[data-ticks="' + key + '"]').innerHTML = new Array(a.rules + 1).join("<i></i>");
      fill("fm." + (key === "elench" ? "elench" : "ace"), a.rules + " rules · " + fmt(a.playbook_tokens) + " tokens · " + fmt(a.rule_tokens_in_context) + " rule tokens in each context");
    });
    var none = arm(rows, "no-rules");
    var others = rows.filter(function (r) { return r.arm !== "no-rules"; }).map(function (r) { return r.correct; });
    fill("fm.honest", "On this test, no rule set was more accurate than no rules: " + none.correct + " of " + none.total +
      " against " + others.join(", ") + ". The gate made the rule set smaller, not more accurate.");
  }

  function renderDrm(d) {
    var rows = d.arms;
    var e = arm(rows, "elench"), rag = arm(rows, "rag"), full = arm(rows, "full"), fo = arm(rows, "rag-facts-only");
    facts("drm", [
      ["Suite", "Our own. The public benchmark for this is not released."],
      ["Inputs", rag.SourceUpdate.total + " scenarios: " + rag.DerivedUpdate.total + " change a conclusion, " + rag["derived, cosmetic"].total + " are cosmetic"],
      ["Context", d.context_top_k + " places, " + d.distractors + " distractor facts"],
      ["Status", '<span class="tags">' + tag("gain") + tag("small") + "</span>"]
    ]);
    $('[data-chart="drm"]').innerHTML =
      bars("Conclusion updates, correct", rows, function (r) { return r.DerivedUpdate.correct; },
        function (r) { return r.DerivedUpdate.correct + "/" + r.DerivedUpdate.total; }, e.DerivedUpdate.total) +
      bars("Cosmetic updates, correct", rows, function (r) { return r["derived, cosmetic"].correct; },
        function (r) { return r["derived, cosmetic"].correct + "/" + r["derived, cosmetic"].total; }, e["derived, cosmetic"].total) +
      bars("Context size, tokens", rows, function (r) { return r.context_tokens; }, function (r) { return fmt(r.context_tokens); });
    var missed = rag["new fact in context"].total - rag["new fact in context"].correct;
    findings("drm", [
      ["gain", "Elench is correct in " + e.DerivedUpdate.correct + " of " + e.DerivedUpdate.total + " update scenarios with " + fmt(e.context_tokens) + " context tokens. The full history is also correct, with " + fmt(full.context_tokens / e.context_tokens, 1) + "× the tokens."],
      ["gain", "RAG is wrong when the new fact is not in its " + d.context_top_k + " places (" + missed + " of 14). The old conclusion is in its context in " + rag["old conclusion in context"].correct + " of 14 scenarios. In the Elench context: " + e["old conclusion in context"].correct + "."],
      ["gain", "When a rebuild kept the meaning, the chain stopped and " + e.calls_saved + " model calls were saved. RAG with facts only gets " + fo["derived, cosmetic"].correct + " of 6 cosmetic scenarios."],
      ["limit", "One run of a small suite. In " + e.supersedes_to_distractor + " cases, the engine marked a distractor fact as replaced. No question asks about a distractor, so the accuracy does not show this error."]
    ]);
    return { id: "B-01", q: "Does a conclusion follow a changed fact?", res: "Elench " + e.DerivedUpdate.correct + "/14 · RAG " + rag.DerivedUpdate.correct + "/14", tags: ["gain", "small"] };
  }

  function renderLme(d, m) {
    var rows = d.arms;
    var rag = arm(rows, "rag-k5"), e = arm(rows, "elench-k5");
    facts("lme", [
      ["Suite", "LongMemEval, knowledge updates"],
      ["Inputs", rows[0].total + " questions, about " + fmt(e.facts) + " facts each"],
      ["Context", "5 or 10 facts"],
      ["Status", '<span class="tags">' + tag("null") + tag("eng") + "</span>"]
    ]);
    $('[data-chart="lme"]').innerHTML =
      bars("Correct answers", rows, function (r) { return r.correct; }, function (r) { return r.correct + "/" + r.total; }, rows[0].total) +
      chart("Memory file, one long history", [
        { label: "Version per fact", value: m.store_mb_fact_generations.value, text: fmt(m.store_mb_fact_generations.value) + " MB" },
        { label: "Version per session", value: m.store_mb_session_generations.value, text: fmt(m.store_mb_session_generations.value, 1) + " MB", tone: "hi" }
      ], null, fmt(m.store_mb_fact_generations.value) + " MB") +
      chart("Time to solve a context, " + fmt(m.lock_graph.facts) + " facts", [
        { label: "Before", value: m.lock_ms_before.value, text: fmt(m.lock_ms_before.value, 1) + " ms" },
        { label: "Now", value: m.lock_ms_after.value, text: fmt(m.lock_ms_after.value, 1) + " ms", tone: "hi" }
      ], null, fmt(m.lock_ms_before.value, 1) + " ms");
    findings("lme", [
      ["null", "RAG is correct in " + rag.correct + " of " + rag.total + " and Elench in " + e.correct + " of " + e.total + ". The facts have dates, so the model selects the newest value without help. The value of Elench is in conclusions made from facts (B-01), not in the retrieval of single facts."],
      ["eng", "One saved version for each session, not for each fact, took the memory file of one history from " + fmt(m.store_mb_fact_generations.value) + " MB to " + fmt(m.store_mb_session_generations.value, 1) + " MB."],
      ["eng", "The solver now reads only the links of the items that it can select. On a graph of " + fmt(m.lock_graph.facts) + " facts, " + fmt(m.lock_ms_before.value, 1) + " ms became " + fmt(m.lock_ms_after.value, 1) + " ms, with the same results."]
    ]);
    return { id: "B-02", q: "Do long histories of source facts need the graph?", res: "RAG " + rag.correct + "/" + rag.total + " · Elench " + e.correct + "/" + e.total, tags: ["null", "eng"] };
  }

  function renderRace(d) {
    var rows = d.arms;
    var none = arm(rows, "no-rules"), e = arm(rows, "elench"), full = arm(rows, "elench-full"), ace = arm(rows, "ace-style");
    var best = rows.filter(function (r) { return r.arm !== "no-rules"; }).reduce(function (a, b) { return b.correct > a.correct ? b : a; });
    facts("race", [
      ["Suite", "BioASQ factoid questions, test set"],
      ["Inputs", none.total + " questions, one model call each, exact match"],
      ["Arms", "No rules, two Elench arms, and Elench with the gate off"],
      ["Status", '<span class="tags">' + tag("null") + tag("gain") + "</span>"]
    ]);
    $('[data-chart="race"]').innerHTML =
      bars("Correct answers", rows, function (r) { return r.correct; }, function (r) { return r.correct + "/" + r.total; }, none.total) +
      bars("Size of the rule set, tokens", rows, function (r) { return r.playbook_tokens; }, function (r) { return fmt(r.playbook_tokens); }) +
      bars("Rule tokens in one context", rows, function (r) { return r.rule_tokens_in_context; }, function (r) { return fmt(r.rule_tokens_in_context); });
    findings("race", [
      ["null", "No rule set is more accurate than no rules: " + none.correct + " of " + none.total + " against " + [e.correct, full.correct, ace.correct].join(", ") + ". No difference is real by the rule written before the test."],
      ["gain", "The gate keeps the rule set small: " + fmt(e.playbook_tokens) + " and " + fmt(full.playbook_tokens) + " tokens against " + fmt(ace.playbook_tokens) + " with the gate off. With rule selection, a question gets " + fmt(e.rule_tokens_in_context) + " rule tokens on average."],
      ["limit", "The correct fact is in the context for " + none.gold_retrieved + " of " + none.total + " questions, so rules have little to add. Exact match does not accept a changed form (\"chromosome 20\" for \"20\"), and a rule often changes the form."]
    ]);
    return { id: "B-03", q: "Do evolved rules help one-turn answers?", res: "No rules " + none.correct + "/" + none.total + " · best rule set " + best.correct + "/" + best.total, tags: ["null", "gain"] };
  }

  function renderGdv(d) {
    var rows = d.arms;
    var base = arm(rows, "no-rules"), ace = arm(rows, "ace-style"), e = arm(rows, "elench");
    var p = d.pairs["elench minus no-rules"], q = d.pairs["elench minus ace-style"], s = d.pairs["ace-style minus no-rules"];
    var TAG = { higher: "pass", lower: "fail", "no real gap": "null" };
    var WORDS = { higher: "a real gap", lower: "a real gap, in the other direction", "no real gap": "no real gap" };
    function ci(x) { return "95 % CI [" + signed(x.ci_low, 3) + ", " + signed(x.ci_high, 3) + "]"; }
    facts("gdv", [
      ["Suite", "GDVBench, text of each paper"],
      ["Inputs", base.total + " test inputs, up to 20 search turns each"],
      ["Score", "Jaccard against expert curators"],
      ["Arms", "No rules, Elench, and Elench with the gate off"],
      ["Status", '<span class="tags">' + tag(TAG[p.verdict]) + tag(TAG[q.verdict]) + "</span>"]
    ]);
    $('[data-chart="gdv"]').innerHTML =
      bars("Mean Jaccard", rows, function (r) { return r.jaccard; }, function (r) { return fmt(r.jaccard, 3); }, 1, "1.0") +
      chart("Precision and recall", rows.reduce(function (out, r) {
        return out.concat([
          { label: name(r.arm) + ", precision", value: r.precision, text: fmt(r.precision, 2), tone: tone(r.arm) },
          { label: name(r.arm) + ", recall", value: r.recall, text: fmt(r.recall, 2), tone: tone(r.arm) }
        ]);
      }, []), 1, "1.0") +
      bars("Size of the rule set, tokens", rows, function (r) { return r.playbook_tokens; }, function (r) { return fmt(r.playbook_tokens); });
    function verdict(key, x, other, more) {
      var box = $('[data-gdv-verdict="' + key + '"]');
      box.classList.toggle("null", x.verdict === "no real gap");
      box.innerHTML = '<div class="big"><span class="num">' + signed(x.mean, 3) + '</span><span class="ci">' + ci(x) + "</span></div>" +
        '<div class="txt"><p>Paired difference, Elench minus ' + other + ", over " + x.n + " inputs. Higher on " + x.higher + ", lower on " + x.lower + ", equal on " + x.equal + ".</p>" +
        "<p>The rule written before the run: a mean of " + fmt(d.gap, 2) + " or more, and an interval without 0. Verdict: <strong>" + WORDS[x.verdict] + "</strong>." + more + "</p></div>";
    }
    verdict("no-rules", p, "no rules", "");
    verdict("ace-style", q, "no gate", " The Elench rule set has " + Math.round(100 * e.playbook_tokens / ace.playbook_tokens) + " % of the tokens: " +
      fmt(e.playbook_tokens) + " against " + fmt(ace.playbook_tokens) + ".");
    findings("gdv", [
      ["gain", "With the Elench rules, false positives went from " + base.fp + " to " + e.fp + ". An answer has " + fmt(e.entries, 1) + " entries on average, against " + fmt(base.entries, 1) + " with no rules. The curators give " + fmt(d.curator_entries, 1) + "."],
      ["limit", "The Elench rules also lose correct entries: recall went from " + fmt(base.recall, 2) + " to " + fmt(e.recall, 2) + ". On the " + d.inputs_many + " inputs with 2 or more curator entries, the no-gate arm is higher: " + fmt(ace.jaccard_many, 2) + " against " + fmt(e.jaccard_many, 2) + ". On the " + d.inputs_one + " inputs with one entry, Elench is higher: " + fmt(e.jaccard_one, 2) + " against " + fmt(ace.jaccard_one, 2) + "."],
      ["limit", "The no-gate arm against no rules: " + signed(s.mean, 3) + ", " + ci(s) + ". No rule was written for this pair before the run. It keeps the recall (" + fmt(ace.recall, 2) + ") with " + ace.rules + " rules. Elench has " + e.rules + " rules."],
      ["limit", "One training run for each arm, and one run for each test input. The score counts the category of each experiment, not its text. The agent reads the text of a paper with no figures. The no-gate arm is Elench with the gate off, not a different system."]
    ]);
    return { id: "B-04", q: "Do evolved rules help a search agent?", res: signed(p.mean, 3) + " Jaccard vs no rules, " + ci(p) + " · " + signed(q.mean, 3) + " vs no gate", tags: [TAG[p.verdict], TAG[q.verdict]] };
  }

  function renderSummary(rows) {
    $("[data-summary] tbody").innerHTML = rows.map(function (r) {
      return '<tr><th scope="row"><a href="#' + r.id.toLowerCase() + '">' + r.id + "</a></th><td>" + esc(r.q) + '</td><td class="res">' + esc(r.res) +
        '</td><td><span class="tags">' + r.tags.map(tag).join("") + "</span></td></tr>";
    }).join("");
  }

  function renderData(d) {
    initRepo(d.repo_url);
    renderLedger(d);
    renderFailure(d);
    var rows = [];
    if (d.drm) rows.push(renderDrm(d.drm));
    if (d.longmemeval) rows.push(renderLme(d.longmemeval, d.measured_elsewhere));
    if (d.race_test) rows.push(renderRace(d.race_test));
    if (d.gdvbench) rows.push(renderGdv(d.gdvbench));
    renderSummary(rows);
  }

  function init() {
    initTheme();
    fetch("./data/results.json")
      .then(function (r) { if (!r.ok) throw new Error(r.status); return r.json(); })
      .then(renderData)
      .catch(function (err) {
        $("[data-load-error]").hidden = false;
        console.error("results.json:", err);
      });
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
})();
