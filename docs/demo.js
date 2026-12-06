// The memory and solver debugger: one scenario, five steps, four saved versions.
(function () {
  "use strict";

  var TEXT = {
    f1: "The office is in Paris.",
    d1: "Book a train to Paris.",
    f2: { changed: "The office moved to Berlin.", cosmetic: "The office is in Paris, at 12 rue de Rivoli." },
    d2: "Book a train to Berlin."
  };
  var IDS = { f1: "F1", d1: "P1", f2: "F2", d2: "P2" };

  // For each step: the version on the graph, the current version, and the saved versions.
  var STEPS = {
    1: { show: 2, current: 2, saved: 2 },
    2: { show: 3, current: 3, saved: 3 },
    3: { show: 4, current: 4, saved: 4, rebuild: true },
    4: { show: 4, current: 4, saved: 4, solve: true },
    5: { show: 2, current: 2, saved: 4 }
  };

  var NS = "http://www.w3.org/2000/svg";
  var H = 86, BAND = 24;
  var LAYOUTS = {
    wide: { box: "0 0 640 330", w: 240, pos: { f1: [16, 18], f2: [384, 18], d1: [16, 226], d2: [384, 226] } },
    narrow: { box: "0 0 340 470", w: 270, pos: { f1: [40, 10], f2: [40, 126], d1: [40, 242], d2: [40, 358] } }
  };

  var state = { step: 1, variant: "changed", preview: null };
  var narrowQuery = matchMedia("(max-width: 640px)");

  function node(key, version, extra) {
    var kind = key.charAt(0) === "f" ? "FACT" : "PLAN";
    var text = key === "f2" ? TEXT.f2[state.variant] : TEXT[key];
    var n = { key: key, id: IDS[key], kind: kind, text: text, version: version };
    Object.keys(extra || {}).forEach(function (k) { n[k] = extra[k]; });
    return n;
  }

  // The graph of one saved version. Edges are [from, to, kind].
  function version(k) {
    if (k === 1) return { nodes: [node("f1", 1)], edges: [] };
    if (k === 2) return { nodes: [node("f1", 1), node("d1", 2)], edges: [["d1", "f1", "depends"]] };
    if (k === 3) {
      return {
        nodes: [node("f1", 1, { replaced: true }), node("f2", 3), node("d1", 2, { stale: true })],
        edges: [["d1", "f1", "depends"], ["f2", "f1", "replaces"]]
      };
    }
    if (state.variant === "changed") {
      return {
        nodes: [node("f1", 1, { replaced: true }), node("f2", 3), node("d1", 2, { replaced: true }), node("d2", 4, { fresh: true })],
        edges: [["d1", "f1", "depends"], ["f2", "f1", "replaces"], ["d2", "f2", "depends"], ["d2", "d1", "replaces"]]
      };
    }
    return {
      nodes: [node("f1", 1, { replaced: true }), node("f2", 3), node("d1", 2, { idKept: true })],
      edges: [["f2", "f1", "replaces"], ["d1", "f2", "rewired"]]
    };
  }

  // What the solver selects: no replaced item, no stale item, and each plan with its facts.
  function solve(g) {
    var byKey = {};
    g.nodes.forEach(function (n) { byKey[n.key] = n; });
    return g.nodes.map(function (n) {
      var why = null;
      if (n.replaced) {
        var by = g.edges.filter(function (e) { return e[1] === n.key && e[2] === "replaces"; })[0];
        why = "replaced by " + (by ? byKey[by[0]].id : "a newer item");
      } else if (n.stale) {
        why = "stale: its fact was replaced";
      }
      return { node: n, in: !why, why: why };
    });
  }

  function el(name, attrs, text) {
    var e = document.createElementNS(NS, name);
    Object.keys(attrs || {}).forEach(function (k) { e.setAttribute(k, attrs[k]); });
    if (text != null) e.textContent = text;
    return e;
  }

  function anchor(layout, key, side) {
    var p = layout.pos[key];
    return { top: [p[0] + layout.w / 2, p[1]], bottom: [p[0] + layout.w / 2, p[1] + H],
             left: [p[0], p[1] + H / 2], right: [p[0] + layout.w, p[1] + H / 2] }[side];
  }

  // A straight line between neighbours, or a curve in the gutter when a node is between them.
  function edgePath(layout, from, to) {
    var a = layout.pos[from], b = layout.pos[to], s, e;
    if (a[1] === b[1]) {
      s = anchor(layout, from, a[0] > b[0] ? "left" : "right");
      e = anchor(layout, to, a[0] > b[0] ? "right" : "left");
    } else if (layout === LAYOUTS.wide || Math.abs(a[1] - b[1]) < 150) {
      s = anchor(layout, from, a[1] > b[1] ? "top" : "bottom");
      e = anchor(layout, to, a[1] > b[1] ? "bottom" : "top");
    } else {
      var left = from === "d1";
      s = anchor(layout, from, left ? "left" : "right");
      e = anchor(layout, to, left ? "left" : "right");
      var cx = left ? 4 : layout.pos[from][0] + layout.w + 26;
      return { d: "M" + s + " C" + cx + "," + s[1] + " " + cx + "," + e[1] + " " + e, label: null };
    }
    return { d: "M" + s + " L" + e, label: [(s[0] + e[0]) / 2, (s[1] + e[1]) / 2], vertical: a[1] !== b[1] };
  }

  function tagFor(n, r, mode) {
    if (mode === "solve") return r.in ? ["t-in", "IN"] : ["t-out", "OUT"];
    if (n.stale) return ["t-stale", "STALE"];
    if (n.replaced) return ["t-replaced", "REPLACED"];
    if (mode === "rebuild" && n.fresh) return ["t-new", "NEW ID"];
    if (mode === "rebuild" && n.idKept) return ["t-kept", "ID KEPT"];
    return null;
  }

  function drawGraph(svg, g, results, mode) {
    var layout = narrowQuery.matches ? LAYOUTS.narrow : LAYOUTS.wide;
    svg.setAttribute("viewBox", layout.box);
    Array.prototype.slice.call(svg.querySelectorAll("g, defs")).forEach(function (x) { x.remove(); });

    var defs = el("defs");
    ["replaces", "depends", "rewired"].forEach(function (kind) {
      var mk = el("marker", { id: "ah-" + kind, viewBox: "0 0 10 10", refX: "9", refY: "5",
        markerWidth: "7", markerHeight: "7", orient: "auto-start-reverse" });
      mk.appendChild(el("path", { d: "M0 0L10 5L0 10z", "class": "ah-" + kind }));
      defs.appendChild(mk);
    });
    svg.appendChild(defs);

    var edges = el("g");
    g.edges.forEach(function (edge) {
      var p = edgePath(layout, edge[0], edge[1]);
      edges.appendChild(el("path", { d: p.d, "class": "edge " + edge[2], "marker-end": "url(#ah-" + edge[2] + ")" }));
      if (!p.label) return;
      var label = edge[2] === "replaces" ? "replaces" : edge[2] === "rewired" ? "depends on (new)" : "depends on";
      edges.appendChild(el("text", { x: p.label[0] + (p.vertical ? 6 : -28), y: p.label[1] - (p.vertical ? 0 : 6), "class": "edge-label" }, label));
    });
    svg.appendChild(edges);

    g.nodes.forEach(function (n, i) {
      var r = results[i], p = layout.pos[n.key];
      var cls = ["node"];
      if (n.replaced) cls.push("replaced");
      if (n.stale) cls.push("stale");
      if (mode === "solve" && r.in) cls.push("locked");
      if (mode === "rebuild" && n.idKept) cls.push("kept");
      var grp = el("g", { "class": cls.join(" "), transform: "translate(" + p[0] + "," + p[1] + ")" });
      grp.appendChild(el("rect", { "class": "box", width: layout.w, height: H, rx: 1 }));
      grp.appendChild(el("rect", { "class": "band", x: 1, y: 1, width: layout.w - 2, height: BAND - 1 }));
      grp.appendChild(el("text", { x: 10, y: 16, "class": "nid" }, n.id));
      grp.appendChild(el("text", { x: 36, y: 16, "class": "kind" }, n.kind + " · v" + n.version));
      var tag = tagFor(n, r, mode);
      if (tag) {
        var tw = tag[1].length * 6.6 + 10;
        var t = el("g", { "class": "tag " + tag[0], transform: "translate(" + (layout.w - tw - 6) + ",5)" });
        t.appendChild(el("rect", { width: tw, height: 15, rx: 1 }));
        t.appendChild(el("text", { x: 5, y: 11 }, tag[1]));
        grp.appendChild(t);
      }
      fitText(grp, n.text, layout.w - 20);
      grp.appendChild(el("title", null, n.id + ": " + n.text));
      svg.appendChild(grp);
    });
  }

  // SVG text does not wrap: break a long text into two lines.
  function fitText(grp, text, width) {
    var max = Math.floor(width / 7.2);
    var lines = [text];
    if (text.length > max) {
      var cut = text.lastIndexOf(" ", max);
      lines = [text.slice(0, cut), text.slice(cut + 1)];
    }
    lines.forEach(function (line, i) {
      grp.appendChild(el("text", { x: 10, y: lines.length === 1 ? 59 : 50 + i * 18, "class": "txt" }, line));
    });
  }

  function esc(s) { return String(s).replace(/[&<>"]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]; }); }
  function tag(cls, text) { return '<span class="state ' + cls + '">' + text + "</span>"; }

  function readout(k, g, results, mode) {
    var ins = results.filter(function (r) { return r.in; });
    var outs = results.filter(function (r) { return !r.in; });
    var stale = g.nodes.filter(function (n) { return n.stale; });
    var replaced = g.nodes.filter(function (n) { return n.replaced; });
    function row(r) {
      return "<li><span class=\"io " + (r.in ? "in" : "out") + "\">" + (r.in ? "IN" : "OUT") + "</span><span class=\"id\">" + r.node.id +
        "</span><span>" + esc(r.node.text) + (r.why ? '<span class="why">' + esc(r.why) + "</span>" : "") + "</span></li>";
    }
    var html = '<div class="ro-head"><span>context.lock · VERSION ' + k + (state.preview ? " · READ ONLY" : "") + "</span>" + tag("state-ok", "CONSISTENT") + "</div>";
    if (mode === "rebuild") {
      html += '<div class="ro-sec"><p class="ro-label">REBUILD</p>' + (state.variant === "changed"
        ? "<p class=\"ro-none\">P1 → P2 · meaning changed · new id</p>"
        : "<p class=\"ro-none\">P1 → P1 · meaning kept · same id · 0 more rebuilds</p>") + "</div>";
    }
    html += '<div class="ro-sec"><p class="ro-label">SELECTED</p><ul class="ro-list">' + ins.map(row).join("") + "</ul></div>";
    html += '<div class="ro-sec"><p class="ro-label">LEFT OUT</p>' + (outs.length ? '<ul class="ro-list">' + outs.map(row).join("") + "</ul>" : '<p class="ro-none">none</p>') + "</div>";
    html += '<div class="ro-sec"><p class="ro-label">STALE SET</p>' + (stale.length
      ? '<p class="ro-stale">' + stale.map(function (n) { return n.id; }).join(", ") + "</p>" : '<p class="ro-none">empty</p>') + "</div>";
    html += '<div class="ro-sec"><p class="ro-label">RULES CHECKED</p><ul class="ro-checks">' +
      "<li><span>A replaced item stays out</span>" + (replaced.length ? tag("state-drop", replaced.length + " OUT") : tag("state-null", "NONE")) + "</li>" +
      "<li><span>A stale item stays out</span>" + (stale.length ? tag("state-warn", stale.length + " OUT") : tag("state-null", "NONE")) + "</li>" +
      "<li><span>A plan goes in with its facts</span>" + tag("state-ok", "MET") + "</li>" +
      "<li><span>No conflicting pair</span>" + tag("state-keep", "NONE") + "</li></ul></div>";
    return html;
  }

  function narrative(step) {
    var f2 = TEXT.f2[state.variant];
    switch (step) {
      case 1: return "<h3>Learn and derive</h3><p>The agent learns the fact F1, <em>" + esc(TEXT.f1) + "</em> Then it makes the plan P1 from it: <em>" + esc(TEXT.d1) + "</em></p>" +
        "<p>P1 records that it depends on F1. Each change is saved as a new version that never changes: versions 1 and 2.</p>";
      case 2: return "<h3>Fact update</h3><p>A new fact F2 arrives: <em>" + esc(f2) + "</em> The engine finds that it replaces F1.</p>" +
        "<p>P1 depends on F1, so P1 becomes <strong>stale</strong>. Nothing is rebuilt at this step: a stale item is rebuilt only when the agent asks.</p>";
      case 3: return state.variant === "changed"
        ? "<h3>Rebuild: the meaning changed</h3><p>The engine writes the plan again from F2 and compares the meaning. The meaning changed, so the new plan gets a <strong>new id</strong>, P2, and replaces P1. Items that depend on P1 are rebuilt in turn.</p>"
        : "<h3>Rebuild: the meaning is the same</h3><p>The update was cosmetic. The rewrite means the same, so the plan <strong>keeps its id</strong>, P1, and now depends on F2. Items that depend on P1 see no change and are not rebuilt: the chain stops here.</p>";
      case 4: return "<h3>Solve the context</h3><p>Before the model call, the solver selects the most useful set with no conflict. A replaced or stale item stays out, and a plan goes in only with its facts. The result is the <strong>context.lock</strong>: the version, the selected items and the dropped conflicts.</p>";
      case 5: return "<h3>Rollback</h3><p>One step makes version 2 the current version again. Nothing is erased: versions 3 and 4 stay saved, and you can select them below.</p>";
    }
  }

  function timeline(cfg) {
    var html = "";
    for (var k = 1; k <= cfg.saved; k++) {
      var cls = (k === cfg.current ? "current" : "") + (k > cfg.current ? " later" : "");
      html += '<button type="button" class="' + cls.trim() + '" data-version="' + k + '" aria-pressed="' + (state.preview === k) + '"' +
        ' aria-label="Version ' + k + (k === cfg.current ? ", current" : "") + '">v' + k + (k === cfg.current ? " ●" : "") + "</button>";
    }
    return html;
  }

  function render(focusTab) {
    var cfg = STEPS[state.step];
    var k = state.preview || cfg.show;
    var mode = state.preview ? "solve" : cfg.solve ? "solve" : cfg.rebuild ? "rebuild" : "plain";
    var g = version(k);
    var results = solve(g);

    document.querySelectorAll("[data-stepper] [role=tab]").forEach(function (tab, i) {
      var on = i + 1 === state.step;
      tab.setAttribute("aria-selected", String(on));
      tab.tabIndex = on ? 0 : -1;
      if (on && focusTab) tab.focus();
    });
    document.querySelectorAll("[data-variant]").forEach(function (b) {
      b.setAttribute("aria-pressed", String(b.dataset.variant === state.variant));
    });
    drawGraph(document.querySelector("[data-graph]"), g, results, mode);
    document.querySelector("[data-graph-desc]").textContent = "Version " + k + ". " + results.map(function (r) {
      return r.node.id + " " + r.node.text + (r.node.stale ? " (stale)" : "") + (r.node.replaced ? " (replaced)" : "");
    }).join(" ");
    document.querySelector("[data-readout]").innerHTML = readout(k, g, results, mode);
    document.querySelector("[data-timeline]").innerHTML = timeline(cfg);
    document.querySelector("[data-timeline-hint]").textContent = state.preview
      ? "You look at version " + state.preview + ", read only. Select v" + cfg.current + " to go back to the current version."
      : "Select a version to look at it. Nothing changes.";
    document.querySelector("[data-demo-text]").innerHTML = narrative(state.step);
    document.getElementById("demo-panel").setAttribute("aria-labelledby", "step-" + state.step);
    document.querySelector("[data-step-count]").textContent = state.step + " / 5";
    document.querySelector("[data-step-prev]").disabled = state.step === 1;
    document.querySelector("[data-step-next]").disabled = state.step === 5;
  }

  function go(step, focusTab) {
    state.step = Math.min(5, Math.max(1, step));
    state.preview = null;
    render(focusTab);
  }

  function init() {
    if (!document.querySelector("[data-graph]")) return;
    var tabs = Array.prototype.slice.call(document.querySelectorAll("[data-stepper] [role=tab]"));
    tabs.forEach(function (tab, i) {
      tab.addEventListener("click", function () { go(i + 1); });
      tab.addEventListener("keydown", function (e) {
        var to = { ArrowRight: state.step + 1, ArrowLeft: state.step - 1, Home: 1, End: 5 }[e.key];
        if (to) { e.preventDefault(); go(to, true); }
      });
    });
    document.querySelector("[data-step-prev]").addEventListener("click", function () { go(state.step - 1); });
    document.querySelector("[data-step-next]").addEventListener("click", function () { go(state.step + 1); });
    document.querySelector("[data-variant-group]").addEventListener("click", function (e) {
      var b = e.target.closest("[data-variant]");
      if (!b) return;
      state.variant = b.dataset.variant;
      render();
    });
    document.querySelector("[data-timeline]").addEventListener("click", function (e) {
      var b = e.target.closest("[data-version]");
      if (!b) return;
      var k = Number(b.dataset.version);
      state.preview = k === STEPS[state.step].current || k === state.preview ? null : k;
      render();
      var again = document.querySelector('[data-version="' + k + '"]');
      if (again) again.focus();
    });
    narrowQuery.addEventListener("change", function () { render(); });
    render();
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
})();
