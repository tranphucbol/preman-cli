// The recording's `--db-dump`: print every request that reached the fixture servers during the
// case, in arrival order.
import { PORTS } from "./ports.mjs";

const response = await fetch(`http://127.0.0.1:${PORTS.control}/dump`);
process.stdout.write(await response.text());
