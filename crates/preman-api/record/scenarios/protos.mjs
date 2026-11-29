// api/protos.ts: the method index and request skeletons, over protos that reach every branch of
// the descriptor walk - scalars, repeats, maps, enums at every depth, nested and recursive
// messages, the bundled google types, colliding names, and the specs that will not load.
const RESOURCES = ".postman/resources.yaml";

function resources(...specs) {
  return [
    "workspace:",
    "  id: 11111111-2222-3333-4444-555555555555",
    "localResources:",
    "  specs:",
    ...specs.map((spec) => `    - ../protos/${spec}`),
    "",
  ].join("\n");
}

const lines = (...rows) => [...rows, ""].join("\n");

const SCALARS = lines(
  'syntax = "proto3";',
  "package shop.v1;",
  'import "google/protobuf/timestamp.proto";',
  'import "google/protobuf/struct.proto";',
  'import "google/protobuf/any.proto";',
  'import "google/protobuf/wrappers.proto";',
  'import "google/protobuf/duration.proto";',
  'import "google/protobuf/empty.proto";',
  'import "google/protobuf/field_mask.proto";',
  "enum Status { STATUS_UNSPECIFIED = 0; STATUS_OPEN = 1; }",
  "message Money { int64 units = 1; int32 nanos = 2; string currency = 3; }",
  "message Item {",
  "  string sku = 1;",
  "  Money price = 2;",
  "  repeated string tags = 3;",
  "  Item parent = 4;",
  "}",
  "message Order {",
  "  enum Kind { KIND_UNSPECIFIED = 0; KIND_GIFT = 1; }",
  "  message Line { string sku = 1; int32 quantity = 2; Line next = 3; Kind kind = 4; }",
  "  string order_id = 1;",
  "  int32 i32 = 2; uint32 u32 = 3; sint32 s32 = 4; fixed32 f32 = 5; sfixed32 sf32 = 6;",
  "  int64 i64 = 7; uint64 u64 = 8; sint64 s64 = 9; fixed64 f64 = 10; sfixed64 sf64 = 11;",
  "  double d = 12; float f = 13; bool flag = 14; bytes blob = 15;",
  "  Status status = 16;",
  "  Kind kind = 17;",
  "  Line line = 18;",
  "  repeated Line lines = 19;",
  "  map<string, string> labels = 20;",
  "  map<string, Item> items_by_sku = 21;",
  "  repeated Item items = 22;",
  "  google.protobuf.Timestamp created_at = 23;",
  "  google.protobuf.Struct extra = 24;",
  "  google.protobuf.Value value = 25;",
  "  google.protobuf.Any detail = 26;",
  "  google.protobuf.StringValue note = 27;",
  "  google.protobuf.Int64Value big = 28;",
  "  google.protobuf.Duration ttl = 29;",
  "  google.protobuf.Empty nothing = 30;",
  "  google.protobuf.FieldMask mask = 31;",
  "  oneof payer { string user_id = 32; string merchant_id = 33; }",
  "  optional string coupon = 34;",
  "  repeated Status statuses = 35;",
  "  repeated int64 ids = 37;",
  "  google.protobuf.ListValue list = 38;",
  "  Shipping shipping = 39;",
  "}",
  "message Shipping { Order.Line first = 1; Order.Kind kind = 2; Address address = 3; }",
  "message Address { string street = 1; Address previous = 2; }",
  "message Ack { string order_id = 1; }",
  "service OrderService {",
  "  rpc Create(Order) returns (Ack);",
  "  rpc Ship(Shipping) returns (Ack);",
  "  rpc Watch(Ack) returns (stream Order);",
  "  rpc Upload(stream Item) returns (Ack);",
  "  rpc Chat(stream Item) returns (stream Item);",
  "  rpc Line(Order.Line) returns (Ack);",
  "}",
);

const COLLIDE_A = lines(
  'syntax = "proto3";',
  "package alpha;",
  'import "beta.proto";',
  "message Request { string id = 1; beta.Request inner = 2; }",
  "message Reply { string id = 1; }",
  "service AlphaService { rpc Get(Request) returns (beta.Reply); rpc Echo(beta.Request) returns (Reply); }",
);

const COLLIDE_B = lines(
  'syntax = "proto3";',
  "package beta;",
  "message Request { int64 id = 1; }",
  "message Reply { bool ok = 1; }",
  "service BetaService { rpc Get(Request) returns (Reply); }",
);

const NO_PACKAGE = lines(
  'syntax = "proto3";',
  "message Outer { message Inner { string id = 1; } Inner inner = 1; Other other = 2; repeated Outer children = 3; }",
  "message Other { string name = 1; Outer.Inner deep = 2; }",
  "service Bare { rpc Do(Outer) returns (Other); rpc lower(Other) returns (Outer); }",
);

// A nested message carrying a field named like a package segment changes how protobufjs writes
// the reference to it, and so whether the walk finds it.
const SHADOWED = lines(
  'syntax = "proto3";',
  "package acme.pay;",
  "message Outer {",
  "  message Inner { string acme = 1; int32 n = 2; }",
  "  message Plain { string id = 1; }",
  "  Inner inner = 1;",
  "  Plain plain = 2;",
  "}",
  "message pay { string id = 1; }",
  "service Payments { rpc Send(Outer) returns (Outer); }",
);

const PROTO2 = lines(
  'syntax = "proto2";',
  "package legacy;",
  "enum Mode { MODE_A = 3; MODE_B = 4; }",
  "enum Late { LATE_ONE = 1; LATE_ZERO = 0; }",
  "enum Aliased { option allow_alias = true; FIRST = 1; ZERO = 0; NONE = 0; }",
  "message Old {",
  "  required string name = 1;",
  "  optional Mode mode = 2;",
  "  optional Aliased aliased = 3;",
  "  repeated group Entry = 4 { optional string key = 5; }",
  "  optional int64 when = 6 [default = 7];",
  "  optional Late late = 7;",
  "}",
  "service Legacy { rpc Call(Old) returns (Old); }",
);

const SORTING = lines(
  'syntax = "proto3";',
  "package sort;",
  "message M { string id = 1; }",
  "service a_service { rpc Zeta(M) returns (M); rpc alpha(M) returns (M); rpc Alpha(M) returns (M); rpc _x(M) returns (M); }",
  "service AService { rpc beta(M) returns (M); rpc B(M) returns (M); }",
  "service A1Service { rpc c(M) returns (M); }",
);

const IMPORTER = lines(
  'syntax = "proto3";',
  "package shop.v1;",
  'import "money.proto";',
  "message Charge { common.Money amount = 1; .common.Money other = 2; }",
  "service Charges { rpc Charge(Charge) returns (common.Money); }",
);

const MONEY = lines(
  'syntax = "proto3";',
  "package common;",
  "message Money { int64 units = 1; }",
  "message Charge { bool paid = 1; }",
);

const BROKEN = lines('syntax = "proto3";', "package broken;", "message Oops { string id = 1 }");

const MISSING_IMPORT = lines(
  'syntax = "proto3";',
  "package gone;",
  'import "nowhere/missing.proto";',
  "message Gone { string id = 1; }",
);

const RECURSIVE_MAP = lines(
  'syntax = "proto3";',
  "package tree;",
  "message Node { string id = 1; map<string, Node> children = 2; repeated Node kids = 3; Node parent = 4; }",
  "message Items { string id = 1; }",
  "message Holder { map<string, string> items = 1; Items list = 2; }",
  "service Trees { rpc Get(Node) returns (Node); rpc Hold(Holder) returns (Holder); }",
);

function workspace(name, specs, protos, call) {
  const files = { [RESOURCES]: resources(...specs) };
  for (const [file, content] of Object.entries(protos)) files[`protos/${file}`] = content;
  return { name, files, call };
}

const index = { fn: "protoIndex", args: ["$ROOT"] };
const skeleton = (methodPath, tokens) => ({ fn: "protoSkeleton", args: ["$ROOT", methodPath, tokens ?? []] });

const SHOP = { "shop/order.proto": SCALARS };
const COLLIDE = { "alpha.proto": COLLIDE_A, "beta.proto": COLLIDE_B };

export const SCENARIOS = [
  { name: "index the fixture", call: index },
  { name: "skeleton for the fixture's echo", call: skeleton("test.echo.EchoService.Echo") },
  {
    name: "skeleton for the fixture's echo with tokens",
    call: skeleton("test.echo.EchoService.Echo", ["message", "user_id", "trace"]),
  },
  { name: "index with no resources file", files: { [RESOURCES]: null }, call: index },
  { name: "skeleton with no resources file", files: { [RESOURCES]: null }, call: skeleton("a.B.C") },
  { name: "index outside a workspace", fixture: null, call: index },
  workspace("index every field kind", ["shop/order.proto"], SHOP, index),
  workspace("skeleton every field kind", ["shop/order.proto"], SHOP, skeleton("shop.v1.OrderService.Create")),
  workspace(
    "skeleton every field kind with tokens",
    ["shop/order.proto"],
    SHOP,
    skeleton("shop.v1.OrderService.Create", ["order_id", "tags", "user_id", "currency", "i64", "status", "sku"]),
  ),
  workspace("skeleton across nested references", ["shop/order.proto"], SHOP, skeleton("shop.v1.OrderService.Ship")),
  workspace("skeleton of a nested request type", ["shop/order.proto"], SHOP, skeleton("shop.v1.OrderService.Line")),
  workspace("skeleton of a streaming method", ["shop/order.proto"], SHOP, skeleton("shop.v1.OrderService.Upload")),
  workspace("skeleton by wire path", ["shop/order.proto"], SHOP, skeleton("/shop.v1.OrderService/Watch")),
  workspace("skeleton of an unknown method", ["shop/order.proto"], SHOP, skeleton("shop.v1.OrderService.Delete")),
  workspace("skeleton of an unknown service", ["shop/order.proto"], SHOP, skeleton("shop.v2.OrderService.Create")),
  workspace("skeleton of an unparsable path", ["shop/order.proto"], SHOP, skeleton("Create")),
  workspace("skeleton of an empty path", ["shop/order.proto"], SHOP, skeleton("  ")),
  workspace("index colliding names", ["alpha.proto"], COLLIDE, index),
  workspace("index colliding names from both", ["alpha.proto", "beta.proto"], COLLIDE, index),
  workspace("skeleton through colliding names", ["alpha.proto"], COLLIDE, skeleton("alpha.AlphaService.Get")),
  workspace("skeleton of the other package's request", ["alpha.proto"], COLLIDE, skeleton("alpha.AlphaService.Echo")),
  workspace(
    "skeleton found in the second spec",
    ["beta.proto", "alpha.proto"],
    COLLIDE,
    skeleton("beta.BetaService.Get", ["id"]),
  ),
  workspace("index without a package", ["bare.proto"], { "bare.proto": NO_PACKAGE }, index),
  workspace("skeleton without a package", ["bare.proto"], { "bare.proto": NO_PACKAGE }, skeleton("Bare.Do")),
  workspace("skeleton without a package, lower", ["bare.proto"], { "bare.proto": NO_PACKAGE }, skeleton("Bare.lower")),
  workspace("skeleton with a shadowing field", ["acme.proto"], { "acme.proto": SHADOWED }, skeleton("acme.pay.Payments.Send")),
  workspace("index proto2", ["legacy.proto"], { "legacy.proto": PROTO2 }, index),
  workspace("skeleton proto2", ["legacy.proto"], { "legacy.proto": PROTO2 }, skeleton("legacy.Legacy.Call", ["name"])),
  workspace("index sorts as the locale does", ["sort.proto"], { "sort.proto": SORTING }, index),
  workspace(
    "skeleton through an import",
    ["importer.proto"],
    { "importer.proto": IMPORTER, "money.proto": MONEY },
    skeleton("shop.v1.Charges.Charge"),
  ),
  workspace(
    "index through an import",
    ["importer.proto", "money.proto"],
    { "importer.proto": IMPORTER, "money.proto": MONEY },
    index,
  ),
  workspace(
    "skeleton of recursive maps",
    ["tree.proto"],
    { "tree.proto": RECURSIVE_MAP },
    skeleton("tree.Trees.Get", ["id"]),
  ),
  workspace("skeleton where a map shadows a type", ["tree.proto"], { "tree.proto": RECURSIVE_MAP }, skeleton("tree.Trees.Hold")),
  workspace(
    "index beside a spec that does not load",
    ["shop/order.proto", "broken.proto"],
    { ...SHOP, "broken.proto": BROKEN },
    index,
  ),
  workspace(
    "index beside a spec whose import is missing",
    ["gone.proto", "shop/order.proto"],
    { ...SHOP, "gone.proto": MISSING_IMPORT },
    index,
  ),
  workspace("index beside a missing spec", ["shop/order.proto", "absent.proto"], SHOP, index),
  workspace(
    "skeleton of an unknown method lists the warnings",
    ["shop/order.proto", "absent.proto", "broken.proto"],
    { ...SHOP, "broken.proto": BROKEN },
    skeleton("shop.v1.OrderService.Nope"),
  ),
  workspace("skeleton when nothing loads", ["absent.proto", "broken.proto"], { "broken.proto": BROKEN }, skeleton("x.Y.Z")),
  workspace("index the same spec twice", ["alpha.proto", "beta.proto", "alpha.proto"], COLLIDE, index),
  workspace("reindex after an edit", ["shop/order.proto", "beta.proto"], { ...SHOP, ...COLLIDE }, {
    fn: "protoIndexTwice",
    args: ["$ROOT", { "$ROOT/protos/beta.proto": COLLIDE_B.replace("Get(Request)", "Fetch(Request)") }],
  }),
  workspace("reindex after a spec breaks", ["beta.proto"], COLLIDE, {
    fn: "protoIndexTwice",
    args: ["$ROOT", { "$ROOT/protos/beta.proto": BROKEN }],
  }),
  workspace("reindex after the spec list changes", ["beta.proto"], COLLIDE, {
    fn: "protoIndexTwice",
    args: ["$ROOT", { [`$ROOT/${RESOURCES}`]: resources("alpha.proto") }],
  }),
];
