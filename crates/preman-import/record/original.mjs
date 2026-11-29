// The module `rust-anything record` imports in place of the TypeScript source (`--module`). The
// six bridged functions cross as JSON unchanged, so this only gathers them from their files:
//
//   PREMAN_NATIVE=off rust-anything record crates/preman-import --count 0 \
//     --inputs $PWD/crates/preman-import/record/inputs.jsonl \
//     --module $PWD/crates/preman-import/record/original.mjs \
//     --node-arg=--import=$PWD/rust/ts-source.mjs
export { nameForUrl, looksLikeUrl, parseCurl } from "@preman/core/import/curl.js";
export { nameForMethod, parseGrpcurl } from "@preman/core/import/grpcurl.js";
export { splitWords } from "@preman/core/import/shell.js";
