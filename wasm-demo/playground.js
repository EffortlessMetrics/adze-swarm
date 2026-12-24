// The document supplies every operator, operand and byte range. Do not parse
// source text in JavaScript or infer success from the presence of a tree.
const byId = id => document.getElementById(id);
const source = byId("source");
const examples = document.querySelectorAll(".examples button");
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const maxBytes = 128; // Keep in sync with MAX_BYTES in src/lib.rs.
let parseDocument;
let view = "diagram";
let current;

function show(panel, status, state) {
  for (const id of ["notice", "tree", "document"]) byId(id).hidden = id !== panel;
  const badge = byId("status");
  if (badge.textContent !== status) badge.textContent = status;
  badge.dataset.state = state;
  source.setAttribute("aria-invalid", state === "error" && !source.disabled);
  source.setAttribute("aria-describedby", panel === "notice" ? "limit detail" : "limit");
  for (const id of ["diagram", "json"]) {
    byId(id).disabled = !current;
    byId(id).setAttribute("aria-pressed", id === view);
  }
}

function notice(title, detail, status, state) {
  current = undefined;
  for (const id of ["canvas", "output", "selection", "kind", "range"]) {
    byId(id).replaceChildren();
  }
  byId("message").textContent = title;
  byId("detail").textContent = detail;
  show("notice", status, state);
}

function selectNode(button, node) {
  const { start_byte: start, end_byte: end } = node.range;
  const bytes = current.bytes;
  const text = (a, b) => decoder.decode(bytes.subarray(a, b));
  const mark = document.createElement("mark");
  mark.textContent = text(start, end);
  const selection = byId("selection");
  selection.replaceChildren(text(0, start), mark, text(end));
  selection.scrollTop = Math.max(0, mark.offsetTop - selection.clientHeight / 2);
  byId("kind").textContent = node.kind;
  byId("range").textContent = `Bytes ${start}..${end}`;
  byId("canvas").querySelector('[aria-pressed="true"]')?.setAttribute("aria-pressed", "false");
  button.setAttribute("aria-pressed", "true");
}

// Collapse grammar wrappers and trivia in the diagram only. Leave the
// complete concrete tree and all anonymous tokens available in the JSON.
function branch(node, depth = 0) {
  const children = node.children.map(edge => edge.node).filter(child => !child.flags.extra);
  if ((node.kind === "source_file" || node.kind === "Expression") && children.length === 1) {
    return branch(children[0], depth);
  }

  const item = document.createElement("li");
  const button = document.createElement("button");
  button.type = "button";
  const label = document.createElement("span");
  const symbol = document.createElement("strong");
  const operands = children.filter(child => child.kind === "Expression");
  if (node.kind === "Expression_Sub" || node.kind === "Expression_Mul") {
    if (operands.length !== 2) throw new Error("Expected two arithmetic operands.");
    const subtract = node.kind === "Expression_Sub";
    symbol.setAttribute("aria-hidden", "true");
    symbol.textContent = subtract ? "−" : "×";
    label.textContent = subtract ? "Subtract" : "Multiply";
    button.className = "operator";
  } else if (node.flags.terminal && children.length === 0) {
    symbol.textContent = node.text;
    label.textContent = "Number";
  } else {
    throw new Error(`Unknown arithmetic node: ${node.kind}`);
  }

  const location = document.createElement("small");
  const range = `${node.range.start_byte}..${node.range.end_byte}`;
  location.textContent = `Depth ${depth} · ${range}`;
  location.title = `Level ${depth}, bytes ${range}`;
  button.append(symbol, label, location);
  button.title = `${node.kind} · bytes ${range}`;
  button.setAttribute("aria-pressed", "false");
  button.addEventListener("click", () => selectNode(button, node));
  item.append(button);
  if (operands.length) {
    const list = document.createElement("ul");
    list.append(...operands.map(child => branch(child, depth + 1)));
    item.append(list);
  }
  return item;
}

function render() {
  if (!current) return;
  byId("copy").textContent = "Copy JSON";
  if (view === "json") {
    byId("output").textContent = JSON.stringify(current.value, null, 2);
    show("document", "Parsed", "success");
    byId("output").scrollTo(0, 0);
    return;
  }

  const canvas = byId("canvas");
  const list = document.createElement("ul");
  list.append(branch(current.value.tree.root));
  // Use a vertical outline for longer expressions and large literals.
  const large = list.querySelectorAll("li").length > 5 ||
    [...list.querySelectorAll("strong")].some(el => el.textContent.length > 3);
  list.className = large ? "outline" : "branches";
  canvas.replaceChildren(list);
  show("tree", "Parsed", "success");
  canvas.scrollTo(0, 0);
  list.querySelector("button").click();
}

function update() {
  const input = source.value;
  const bytes = encoder.encode(input);
  byId("clear").disabled = !input;
  byId("limit").textContent = `${bytes.length} / ${maxBytes} bytes`;
  for (const button of examples) {
    button.classList.toggle("chosen", button.querySelector("code").textContent === input);
  }
  if (bytes.length > maxBytes) {
    notice("Expression too long", `Shorten the input to ${maxBytes} UTF-8 bytes or fewer.`, "Invalid input", "error");
    return;
  }
  if (!input) {
    notice("Enter an expression", "Type a number or choose an example to see its tree.", "Empty", "idle");
    return;
  }
  try {
    const value = JSON.parse(parseDocument(input));
    if (value.schema !== "adze.document.v1" || value.language.name !== "arithmetic" ||
        value.metadata.outcome !== "complete" || value.source.byte_len !== bytes.length) {
      throw new Error("Unexpected document. Rebuild the demo and reload this page.");
    }
    current = { value, bytes };
    render();
  } catch (error) {
    if (typeof error === "string") {
      notice("Check your expression", error, "Invalid input", "error");
    } else {
      notice("Could not display the result", error.message, "Parser error", "error");
    }
  }
}

function replace(input) {
  source.value = input;
  update();
  if (!input) source.focus();
  else document.querySelector(".result").scrollIntoView({ block: "nearest" });
}

async function start() {
  try {
    // A local HTTP server can reuse cached bindings even after a failed rebuild.
    // Request both generated files afresh on each page load.
    const load = Date.now();
    const wasm = await import(`./pkg/adze_wasm_demo.js?load=${load}`);
    await wasm.default({
      module_or_path: new URL(`./pkg/adze_wasm_demo_bg.wasm?load=${load}`, import.meta.url),
    });
    parseDocument = wasm.parse_arithmetic_document;
    if (typeof parseDocument !== "function") throw new Error("Rebuild the demo.");
  } catch {
    byId("engine").textContent = "Parser unavailable";
    notice("Could not load WebAssembly",
      "From the repository root, build the demo and serve it over HTTP.\n\n./wasm-demo/build.sh &&\n  python3 -m http.server 8000 --bind 127.0.0.1 --directory wasm-demo\n\nThen open http://127.0.0.1:8000/ in your browser.",
      "Load failed", "error");
    return;
  }
  byId("engine").textContent = "Local WebAssembly";
  source.disabled = false;
  source.addEventListener("input", update);
  byId("clear").addEventListener("click", () => replace(""));
  for (const button of examples) {
    button.disabled = false;
    button.addEventListener("click", () => replace(button.querySelector("code").textContent));
  }
  for (const id of ["diagram", "json"]) {
    byId(id).addEventListener("click", () => {
      view = id;
      render();
    });
  }
  byId("copy").addEventListener("click", async () => {
    const snapshot = current;
    if (!snapshot) return;
    try {
      await navigator.clipboard.writeText(byId("output").textContent);
      if (snapshot === current) byId("copy").textContent = "Copied";
    } catch {
      if (snapshot !== current) return;
      window.getSelection().selectAllChildren(byId("output"));
      byId("copy").textContent = "Selected · copy manually";
    }
  });
  update();
}

start();
