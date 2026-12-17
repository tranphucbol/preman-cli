const http = require("http");

const json = (res, status, value, headers = {}) => {
  res.writeHead(status, { "Content-Type": "application/json", ...headers });
  res.end(JSON.stringify(value));
};

const server = http.createServer(async (req, res) => {
  const { method } = req;
  const path = req.url.split("?")[0];

  // @endpoint GET /echo
  if (path === "/echo") {
    return json(res, 200, {
      method,
      url: req.url,
      query: req.query,
      body: req.body === undefined ? null : req.body,
      bodyType: typeof req.body,
      header: req.headers["x-case"] || null,
    });
  }

  // @endpoint POST /stream
  if (path === "/stream") {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => {
      const text = Buffer.concat(chunks).toString("utf8");
      json(res, 200, { length: text.length, text });
    });
    return;
  }

  // @endpoint GET /status/:code
  if (path.startsWith("/status/")) {
    const code = Number(path.slice("/status/".length));
    res.statusCode = code;
    res.setHeader("X-Teapot", "short and stout");
    return res.end(`status ${code}`);
  }

  // @endpoint GET /chunks
  if (path === "/chunks") {
    res.setHeader("Content-Type", "text/plain");
    res.write("one ");
    res.write("two ");
    return res.end("three");
  }

  // @endpoint GET /boom
  if (path === "/boom") {
    throw new Error("kaboom");
  }

  // @endpoint GET /async-boom
  if (path === "/async-boom") {
    await Promise.resolve();
    throw new Error("later kaboom");
  }

  // @endpoint GET /later
  if (path === "/later") {
    await new Promise((resolve) => setTimeout(resolve, 20));
    return json(res, 202, { waited: true });
  }

  json(res, 404, { error: "Not found", path });
});

server.listen(process.env.PORT || 4500);
