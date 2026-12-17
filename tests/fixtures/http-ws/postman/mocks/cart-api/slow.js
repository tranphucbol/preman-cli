const http = require("http");

const server = http.createServer((req, res) => {
  res.writeHead(200, { "Content-Type": "application/json" });
  res.end(JSON.stringify({ scenario: "slow", path: req.url }));
});

server.listen(process.env.PORT);
