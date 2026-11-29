// Writes `record/inputs.jsonl`: every command line in `commands.mjs` through `splitWords`, and
// every one that splits through both parsers (a grpcurl line handed to the curl parser is a real
// paste mistake, and each parser has to refuse it the same way), plus the URL and method-path
// helpers on their own. Run from the repository root:
//
//   node --import ./rust/ts-source.mjs crates/preman-import/record/inputs.mjs
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { splitWords } from "@preman/core/import/shell.js";
import { CURL_TEXTS, GRPCURL_TEXTS, METHOD_PATHS, URL_WORDS } from "./commands.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));

const lines = [];
const call = (fn, ...args) => lines.push(JSON.stringify({ fn, args }));

const EXTRA_WORDS = [
  [],
  ["curl"],
  ["grpcurl"],
  ["curl", "-X"],
  ["curl", "-H"],
  ["curl", "--url"],
  ["curl", "--data"],
  ["grpcurl", "-d"],
  ["grpcurl", "-H"],
  ["curl", ""],
  ["grpcurl", "", ""],
  ["curl", "https://a.example", "https://b.example"],
  ["grpcurl", "-plaintext", "localhost:50051", "pkg.Svc/Method", "extra"],
];

for (const text of [...CURL_TEXTS, ...GRPCURL_TEXTS]) {
  call("splitWords", text);
  let words;
  try {
    words = splitWords(text);
  } catch {
    continue;
  }
  call("parseCurl", words);
  call("parseGrpcurl", words);
}
for (const words of EXTRA_WORDS) {
  call("parseCurl", words);
  call("parseGrpcurl", words);
}
for (const word of URL_WORDS) {
  call("nameForUrl", word);
  call("looksLikeUrl", word);
}
for (const path of METHOD_PATHS) call("nameForMethod", path);

writeFileSync(join(HERE, "inputs.jsonl"), `${lines.join("\n")}\n`);
console.log(`${lines.length} inputs`);
