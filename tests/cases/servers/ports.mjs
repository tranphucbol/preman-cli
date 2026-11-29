// Fixed ports of the fixture servers the recorded cases talk to. A case names these ports in its
// arguments (`--url localhost:47110`, `--var http_url=http://127.0.0.1:47120`), so they are part
// of the recording: change one here and every case that names it must be recorded again.
export const PORTS = {
  /** reset and dump: what `--db-reset` and `--db-dump` call between cases */
  control: 47100,
  /**
   * plaintext gRPC. Not the fixture's own 19099: the test suite assumes nothing listens there, so
   * every case overlays `config/application-local.yml` to point the LOCAL fallback here instead.
   */
  grpc: 47101,
  grpcTls: 47110,
  grpcMtls: 47111,
  grpcWrongHost: 47112,
  http: 47120,
  https: 47121,
  httpsMtls: 47122,
  httpsWrongHost: 47123,
  /** fake Postman Desktop debugging ports, one per answer `preman migrate` can get */
  cdpNoWindow: 47130,
  cdpStatus500: 47131,
  cdpSignedOut: 47132,
  cdpRefused: 47133,
  /** nothing listens here: connection refused */
  closed: 47199,
};
