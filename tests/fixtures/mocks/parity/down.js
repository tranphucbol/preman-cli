const http = require("http");

// The scenario's error condition answers before this handler is reached.
const server = http.createServer((req, res) => {
  res.writeHead(200, { "Content-Type": "application/json" });
  res.end(JSON.stringify({ scenario: "down", reached: true }));
});

server.listen(process.env.PORT || 4500);
