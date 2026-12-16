const http = require("http");
const fs = require("fs");

// @endpoint GET /files
const server = http.createServer((req, res) => {
  res.end(fs.readdirSync(".").join("\n"));
});

server.listen(process.env.PORT || 4501);
