const express = require("express");
const ordersRouter = require("./routes/orders");

const app = express();
app.use(express.json());

function fakeAuth(req, res, next) {
  req.user = { id: 1, email: "admin@example.com", role: "admin" };
  next();
}

app.use(fakeAuth);
app.use("/orders", ordersRouter);

module.exports = app;
