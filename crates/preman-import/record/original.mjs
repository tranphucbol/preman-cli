// The module `rust-anything record` imports in place of the TypeScript source (`--module`). The
// six bridged functions cross as JSON unchanged, so this only gathers them from their files:
//
//   PREMAN_NATIVE=off rust-anything record rust/core-import-rs --count 0 \
//     --inputs $PWD/rust/core-import-rs/record/inputs.jsonl \
//     --module $PWD/rust/core-import-rs/record/original.mjs \
//     --node-arg=--import=$PWD/rust/ts-source.mjs
export { nameForUrl, looksLikeUrl, parseCurl } from "@preman/core/import/curl.js";
export { nameForMethod, parseGrpcurl } from "@preman/core/import/grpcurl.js";
export { splitWords } from "@preman/core/import/shell.js";
