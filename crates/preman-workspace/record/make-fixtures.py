"""Writes crates/preman-workspace/fixtures: the workspaces the recorded cases read.

Run from the repo root: python3 crates/preman-workspace/record/make-fixtures.py
Edge cases the shared test fixtures do not reach: broken definitions, odd orders, names that
sort differently by code unit and by locale, every environment value type, and the shared
proto root's links.
"""
import os, shutil

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "fixtures")


def put(rel, text=""):
    path = os.path.join(ROOT, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def link(rel, target):
    path = os.path.join(ROOT, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    os.symlink(target, path)


shutil.rmtree(ROOT, ignore_errors=True)

rich = "ws-rich/"
put(rich + ".postman/resources.yaml", """workspace:
  id: ws-123
  extra: kept
localResources:
  specs:
    - ../protos/a/b.proto
    - ../protos/notes.txt
    - ../PROTOS/C.PROTO
    - /Users/Shared/postman-protos/other-repo/api/y.proto
  collections: [../postman/collections/Zeta]
""")
put(rich + ".postman/preman.yaml", """tls:
  extraCaCerts: certs/ca.pem
  insecure: true
  extra: 1
safeEval: true
""")
put(rich + "protos/a/b.proto", 'syntax = "proto3";\n')
put(rich + "protos/notes.txt", "not a proto\n")
coll = rich + "postman/collections/"
put(coll + "Zeta/.resources/definition.yaml", """$kind: collection
name: Zeta Coll
order: 2000
description: the last collection
auth:
  type: ' Bearer '
  credentials:
    token: abc
scripts:
  - type: test
    code: pm.test("x", () => {})
    extra: 1
variables:
  - key: a
    value: 1
  - key: b
    value: {x: 1, y: [true, null]}
  - key: c
    value: off
    disabled: true
  - key: d
    value: gone
    enabled: false
  - key: "10"
    value: null
  - key: "2"
    value: [1, 2.5]
  - key: e
    value: true
  - key: f
  - key: a
    value: second
""")
put(coll + "Zeta/Echo.request.yaml", """$kind: grpc-request
name: Echo
url: localhost:50051
methodPath: pkg.Svc.Echo
order: 1000
""")
put(coll + "Zeta/Echo (2).request.yaml", """$kind: grpc-request
name: Echo
methodPath: Echo
order: 1000
""")
put(coll + "Zeta/nested/.resources/definition.yaml", """$kind: collection
name: Nested
order: 500
auth:
  type: ""
""")
put(coll + "Zeta/nested/Deep.request.yaml", """$kind: http-request
name: Deep
url: https://example.test/deep
method: post
order: 1
auth:
  type: basic
""")
put(coll + "Zeta/nested/Plain.request.yaml", """$kind: http-request
url: https://example.test/plain
""")
put(coll + "Zeta/nested/Other.request.yaml", """$kind: websocket-request
name: Sock
order: 3
""")
put(coll + "Zeta/nested/deeper/Leaf.request.yaml", """$kind: http-request
name: Leaf
url: https://example.test/leaf
method: ""
""")
put(coll + "Zeta/notes.txt", "not a request\n")
put(coll + "Zeta/.hidden/Hidden.request.yaml", "$kind: http-request\nurl: x\n")
link(coll + "Zeta/linked", "nested")
put(coll + "alpha/élan.request.yaml", "$kind: http-request\nname: élan\nurl: u\n")
put(coll + "alpha/Éclair.request.yaml", "$kind: http-request\nname: Éclair\nurl: u\n")
put(coll + "alpha/apple.request.yaml", "$kind: http-request\nname: apple\nurl: u\nmethod: delete\n")
put(coll + "alpha/Banana.request.yaml", "$kind: http-request\nname: Banana\nurl: u\n")
put(coll + "alpha/banana.request.yaml", "$kind: http-request\nname: banana\nurl: u\n")
put(coll + "alpha/nan.request.yaml", "$kind: http-request\nname: nan\nurl: u\norder: .nan\n")
put(coll + "alpha/inf.request.yaml", "$kind: http-request\nname: inf\nurl: u\norder: .inf\n")
put(coll + "alpha/neg.request.yaml", "$kind: http-request\nname: neg\nurl: u\norder: -5\n")
put(coll + "alpha/str-order.request.yaml", "$kind: http-request\nname: str-order\nurl: u\norder: '7'\n")
put(coll + "alpha/list.request.yaml", "- a\n- b\n")
put(coll + "alpha/empty.request.yaml", "")
put(coll + "alpha/auth-set.request.yaml", "$kind: grpc-request\nname: auth-set\nmethodPath: a.b\nauth: !!set {a: ~}\n")
put(coll + "alpha/auth-list.request.yaml", "$kind: grpc-request\nname: auth-list\nmethodPath: ''\nauth: [1]\n")
put(coll + "alpha/anchors.request.yaml", "base: &b {type: APIKEY}\n$kind: http-request\nname: anchors\nurl: u\nauth: *b\n")
put(coll + "alpha/.resources/definition.yaml", "# only a comment\n")
put(coll + ".dot/x.request.yaml", "$kind: http-request\nurl: u\n")
put(coll + "loose.request.yaml", "$kind: http-request\nurl: u\n")
envs = rich + "postman/environments/"
put(envs + "dev.environment.yaml", """name: dev
values:
  - key: host
    value: localhost  # the local one
    enabled: true
  - key: port
    value: 50051
    type: default
""")
put(envs + "Prod.environment.yaml", """name: '  Production  '
values:
  - key: host
    value: "prod.example.test"
""")
put(envs + "blank-name.environment.yaml", "name: ''\nvalues: []\n")
put(envs + "flags.environment.yaml", """values:
  - key: n
    value: 1.50
  - key: big
    value: 1e21
  - key: t
    value: true
  - key: nul
    value: null
  - key: off
    value: x
    enabled: false
  - key: missing
  - key: secret
    value: s3
    type: secret
  - key: n
    value: overwritten
  - key: "1"
    value: one
""")
put(envs + "dupkeys.environment.yaml", "name: first\nname: second\nvalues: []\n")
put(envs + "nameless.environment.yaml", "values:\n  - key: a\n    value: b\n")
put(envs + "empty.environment.yaml", "")
put(envs + "notes.yaml", "name: not an environment\n")
put(rich + "postman/globals/workspace.globals.yaml", "values:\n  - key: g\n    value: 1\n")

def bad(name, files):
    for rel, text in files.items():
        put(name + "/" + rel, text)

bad("ws-bad-definition-yaml", {
    ".postman/resources.yaml": "",
    "postman/collections/c/.resources/definition.yaml": "name: [unclosed\n",
    "postman/collections/c/r.request.yaml": "$kind: http-request\nurl: u\n",
})
bad("ws-bad-definition-shape", {
    "postman/collections/c/.resources/definition.yaml": "order: x\nscripts:\n  - {}\n  - type: 3\nauth:\n  credentials: 3\nvariables:\n  - value: 1\n",
    "postman/collections/c/r.request.yaml": "$kind: http-request\nurl: u\n",
})
bad("ws-bad-definition-root", {
    "postman/collections/c/.resources/definition.yaml": "- a\n",
})
bad("ws-bad-request-yaml", {
    "postman/collections/c/x.request.yaml": "a: 1\na: 2\n",
})
bad("ws-bad-request-docs", {
    "postman/collections/c/two.request.yaml": "a: 1\n---\nb: 2\n",
})
bad("ws-collections-only", {
    "postman/collections/c/r.request.yaml": "$kind: grpc-request\nname: r\nmethodPath: a.B.C\n",
})
bad("ws-no-collections", {".postman/resources.yaml": "workspace: {id: w}\n"})
bad("ws-bad-resources", {".postman/resources.yaml": "workspace: 3\nlocalResources:\n  specs: [1, x.proto]\n  collections: x\n"})
bad("ws-bad-resources-yaml", {".postman/resources.yaml": "localResources: [unclosed\n"})
bad("ws-resources-root", {".postman/resources.yaml": "[]\n"})
bad("ws-bad-config", {
    ".postman/resources.yaml": "",
    ".postman/preman.yaml": "tls:\n  insecure: yes\n  clientCert: 3\nsafeEval: 1\n",
})
bad("ws-bad-config-yaml", {".postman/resources.yaml": "", ".postman/preman.yaml": "tls: {\n"})
bad("ws-empty-config", {".postman/resources.yaml": "", ".postman/preman.yaml": "# nothing\n"})
bad("ws-bad-env", {
    "postman/collections/.keep": "",
    "postman/environments/bad.environment.yaml": "values: 3\n",
    "postman/environments/bad-row.environment.yaml": "name: 4\nvalues:\n  - key: 1\n    value: [x]\n  - {}\n",
})
bad("ws-bad-env-yaml", {"postman/environments/broken.environment.yaml": "values: [\n"})
bad("ws-bad-globals", {"postman/globals/workspace.globals.yaml": "values: {a: 1}\n"})

req = "requests/"
put(req + "grpc-missing.request.yaml", "$kind: grpc-request\n")
put(req + "grpc-full.request.yaml", """$kind: grpc-request
name: Full
url: '{{host}}'
methodPath: pkg.Svc.Call
methodDescriptor: AAAA
message:
  content: '{"a": 1}'
metadata:
  x-id: 1
  flag: true
  empty: null
auth:
  type: apikey
  credentials:
    - key: key
      value: X-Key
    - key: value
      value: 7
settings: {timeout: 5}
schema:
  source: file
  location: ../a.proto
scripts:
  - type: beforeInvoke
    code: 1
order: 10
extra: [kept]
""")
put(req + "grpc-bad.request.yaml", """$kind: grpc-request
name: 3
url: null
methodPath: [a]
message: text
metadata: [{key: k, value: {}}]
auth: {credentials: 3}
settings: []
schema: {location: 1}
scripts: [{}]
order: .nan
""")
put(req + "http-full.request.yaml", """$kind: http-request
url: https://example.test
headers:
  - key: A
    value: 1
    disabled: false
queryParams: {q: x}
body:
  type: formdata
  formdata:
    - key: f
    - key: g
      type: file
      src: ./a.bin
  graphql: {query: '{ a }'}
  file: {src: x}
  content: {a: 1}
""")
put(req + "http-bad.request.yaml", """$kind: http-request
headers: [{key: 1}]
method: 3
body:
  formdata:
    - key: f
      type: blob
    - type: text
  urlencoded: 3
  graphql: {}
  content: [{key: k, value: [1]}]
auth: {credentials: 3}
""")
put(req + "other.request.yaml", "$kind: websocket-request\nname: Sock\n")
put(req + "kind-number.request.yaml", "$kind: 5\nname: five\n")
put(req + "kind-list.request.yaml", "$kind: [a, [b, null]]\n")
put(req + "kind-map.request.yaml", "$kind: {a: 1}\n")
put(req + "no-kind.request.yaml", "name: nothing\n")
put(req + "list.request.yaml", "- 1\n")
put(req + "scalar.request.yaml", "just text\n")
put(req + "empty.request.yaml", "")
put(req + "dup.request.yaml", "$kind: http-request\nurl: a\nurl: b\n")

shared = "shared-root/"
put("targets/repo/api/proto/x.proto", "")
put("targets/other/.keep", "")
link(shared + "repo", "../targets/repo")
link(shared + "dangling", "../targets/missing")
put(shared + "realdir/.keep", "")
put(shared + "plain.txt", "")
link(shared + "Zed", "../targets/other")
