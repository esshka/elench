// Show a deferred patch so the reader can examine the dirty state.
(function () {
  "use strict";
  const root = document.querySelector("[data-local-flow]");
  if (!root) return;
  const graph = root.querySelector(".flow-graph");
  const wires = graph.querySelector("svg");
  const nodes = {};
  for (const node of graph.querySelectorAll("[data-node]")) nodes[node.dataset.node] = node;

  const links = [
    ["price", "subtotal"], ["units", "subtotal"], ["subtotal", "bill"],
    ["fee", "bill"], ["bill", "context"]
  ];
  const paths = links.map(() => {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    wires.appendChild(path);
    return path;
  });

  function connect() {
    const box = graph.getBoundingClientRect();
    const vertical = getComputedStyle(graph).getPropertyValue("--vertical").trim() === "1";
    links.forEach(([input, output], i) => {
      const a = nodes[input].getBoundingClientRect();
      const b = nodes[output].getBoundingClientRect();
      const x = (vertical ? a.left + a.width / 2 : a.right) - box.left;
      const y = (vertical ? a.bottom : a.top + a.height / 2) - box.top;
      const port = output === "context" ? 0.5 : (i % 2 === 0 ? 0.32 : 0.68);
      const u = (vertical ? b.left + b.width * port : b.left) - box.left;
      const v = (vertical ? b.top : b.top + b.height * port) - box.top;
      const mid = vertical ? (y + v) / 2 : (x + u) / 2;
      const control = vertical ? [x, mid, u, mid] : [mid, y, mid, v];
      const arrow = vertical ? "m-4 -6 4 6 4 -6" : "m-6 -4 6 4 -6 4";
      paths[i].setAttribute("d", "M" + x + " " + y + " C" + control.join(" ") + " " + u + " " + v + arrow);
    });
  }

  let edit = "price";
  let step = 1;
  function show(name, value, note, state) {
    const node = nodes[name];
    node.dataset.state = state;
    node.querySelector("strong").textContent = value;
    node.querySelector("small").textContent = note;
  }
  function render() {
    for (const button of root.querySelectorAll("button")) {
      const selected = button.dataset.edit ? button.dataset.edit === edit : +button.dataset.step === step;
      button.setAttribute("aria-pressed", String(selected));
    }
    const changed = step > 0;
    const dirty = step === 1;
    const priceChanged = changed && edit === "price";
    const feeChanged = changed && edit === "fee";
    const price = priceChanged ? 110 : 100;
    const fee = feeChanged ? 10 : 5;
    const total = price * 2 + fee;
    const state = dirty ? "stale" : "fresh";
    const priceState = priceChanged ? state : "base";
    show("price", "$" + price, priceChanged ? "Was $100" : "Order A", priceChanged ? "edit" : "base");
    show("fee", "$" + fee, feeChanged ? "Was $5" : "Flat rate", feeChanged ? "edit" : "base");
    show("subtotal", dirty && priceChanged ? "Stale" : "$" + price * 2,
      feeChanged ? "Unchanged" : "Price × units", priceState);
    show("bill", dirty ? "Stale" : "$" + total, "Subtotal + fee", changed ? state : "base");
    show("context", dirty ? "Withheld" : "$" + total, dirty ? "Bill excluded" : "Bill included", state);
    paths.forEach((path, i) => {
      const source = links[i][0];
      const active = changed && (source === edit || (priceChanged && source === "subtotal") || source === "bill");
      path.dataset.state = active ? state : "base";
    });
    const notes = [
      "The calculation reads the price, units and fee. Elench records each direct dependency.",
      priceChanged
        ? "The price rose by $10. The subtotal and the bill are stale. Both stay out of the context."
        : "Only the fee changed. Elench excludes the stale bill and keeps the $200 subtotal.",
      priceChanged
        ? "Elench runs both functions in order. The new subtotal is $220 and the bill is $225."
        : "Elench runs only the bill function. It uses the saved subtotal and the new fee to get $210."
    ];
    root.querySelector(".flow-note").textContent = notes[step];
    root.querySelector(".flow-version").textContent = "VERSION " + (step + 2);
    connect();
  }

  root.addEventListener("click", function (event) {
    const button = event.target.closest("button");
    if (!button) return;
    if (button.dataset.edit) {
      edit = button.dataset.edit;
      step = 1;
    } else {
      step = +button.dataset.step;
    }
    render();
  });
  render();
  new ResizeObserver(connect).observe(graph);
})();
