// The module `rust-anything record` imports in place of the TypeScript source (`--module`). The
// four bridged functions cross as JSON unchanged, so this only gathers them from their files:
//
//   PREMAN_NATIVE=off rust-anything record rust/core-postman-rs --count 0 \
//     --inputs $PWD/rust/core-postman-rs/record/inputs.jsonl \
//     --module $PWD/rust/core-postman-rs/record/original.mjs \
//     --node-arg=--import=$PWD/rust/ts-source.mjs
export { shape, planWorkspace } from "@preman/core/postman/convert.js";
export { unwrapEnvelope } from "@preman/core/postman/model.js";
export { harvestToken } from "@preman/core/postman/session.js";
