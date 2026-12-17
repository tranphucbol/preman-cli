const http = require("http");

const PORT = process.env.PORT || 4500;

function send(res, status, body) {
  res.writeHead(status, { "Content-Type": "application/json" });
  res.end(JSON.stringify(body));
}

const server = http.createServer(async (req, res) => {
  const { method } = req;
  const url = new URL(req.url, "http://localhost");
  const cart = (await pm.state.get("cart")) || [];

  // @endpoint POST /cart/items
  if (method === "POST" && url.pathname === "/cart/items") {
    const item = req.body;
    if (!item || !item.sku) {
      return send(res, 400, { error: "sku is required" });
    }
    cart.push({ sku: item.sku, qty: item.qty || 1 });
    await pm.state.set("cart", cart);
    console.log("added", item.sku);
    return send(res, 201, { items: cart.length });
  }

  // @endpoint GET /cart
  if (method === "GET" && url.pathname === "/cart") {
    return send(res, 200, { items: cart });
  }

  // @endpoint POST /checkout
  if (method === "POST" && url.pathname === "/checkout") {
    if (cart.length === 0) {
      return send(res, 409, { error: "cart is empty" });
    }
    const order = await pm.state.increment("orders");
    await pm.state.set("cart", []);
    return send(res, 200, { order, items: cart.length });
  }

  send(res, 404, { error: "Not found", path: url.pathname });
});

server.listen(PORT, () => console.log(`cart-api on ${PORT}`));
