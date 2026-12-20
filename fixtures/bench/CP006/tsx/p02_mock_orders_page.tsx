import { useMemo, useState } from "react";
import type { Order } from "../api/types";
import { OrderRow } from "../components/OrderRow";

const MOCK_ORDERS: Order[] = [
  { id: "1001", customer: "Ada Lovelace", total: 129.5, status: "shipped" },
  { id: "1002", customer: "Alan Turing", total: 42.0, status: "pending" },
  { id: "1003", customer: "Grace Hopper", total: 310.25, status: "delivered" },
];

export default function OrdersPage() {
  const [status, setStatus] = useState<Order["status"] | "all">("all");
  const visible = useMemo(
    () => (status === "all" ? MOCK_ORDERS : MOCK_ORDERS.filter((o) => o.status === status)),
    [status],
  );

  return (
    <section>
      <h1>Orders</h1>
      <select value={status} onChange={(e) => setStatus(e.target.value as Order["status"] | "all")}>
        <option value="all">All</option>
        <option value="pending">Pending</option>
        <option value="shipped">Shipped</option>
        <option value="delivered">Delivered</option>
      </select>
      <table>
        <tbody>
          {visible.map((order) => (
            <OrderRow key={order.id} order={order} />
          ))}
        </tbody>
      </table>
    </section>
  );
}
