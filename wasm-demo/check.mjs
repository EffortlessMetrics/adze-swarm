// Run the parser of the built demo under Node.js. Build it first with build.sh.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { initSync, parse_arithmetic, parse_arithmetic_document } from "./pkg/adze_wasm_demo.js";

initSync({ module: await readFile(new URL("./pkg/adze_wasm_demo_bg.wasm", import.meta.url)) });

assert.equal(
  parse_arithmetic("8 - 3 * 2"),
  "Parse successful! Sub(Number(8), (), Mul(Number(3), (), Number(2)))",
);
const { schema, source, tree } = JSON.parse(parse_arithmetic_document("8 - 3 * 2"));
assert.equal(schema, "adze.document.v1");
assert.equal(source.byte_len, 9);
assert.equal(tree.root.children[0].node.children[0].node.kind, "Expression_Sub");
assert.throws(() => parse_arithmetic_document("2 💡 2"), (error) => /bytes 2\.\.6/.test(error));
// The parser still works after an error.
assert.match(parse_arithmetic("7"), /Number\(7\)/);
console.log("WebAssembly parser: all checks passed");
