import React, { useEffect, useState } from "react";
import { Card, Menu } from "./ui";

const currency = new Intl.NumberFormat("en", { style: "currency", currency: "EUR" });

function Empty({ message = "Nothing here yet" }) {
  return <p className="empty">{message}</p>;
}

export function OrderRow({ order, selected, onSelect, ...rest }) {
  const late = order.dueAt < Date.now() && !order.shippedAt;

  return (
    <tr
      {...rest}
      className={`row ${selected ? "row--selected" : ""}`}
      data-order-id={order.id}
      aria-selected={selected}
      onClick={() => onSelect(order.id)}
    >
      <td>#{order.id}</td>
      <td style={{ color: late ? "red" : undefined }}>
        {order.customer.name} &lt;{order.customer.email}&gt;
      </td>
      <td>{currency.format(order.total / 100)}</td>
      {late && <td title="This order is
late">Late</td>}
    </tr>
  );
}

export default function Orders({ host, status }) {
  const [orders, setOrders] = useState([]);
  const [selected, setSelected] = useState(null);

  useEffect(() => {
    let active = true;
    fetch(`/api/orders?status=${status}`)
      .then((response) => response.json())
      .then((data) => active && setOrders(data.orders));
    return () => {
      active = false;
    };
  }, [status]);

  if (orders.length === 0) {
    return <Empty />;
  }

  return (
    <>
      {/* The menu stays visible while the list loads. */}
      <Menu.Bar for="orders" icon=<svg viewBox="0 0 8 8" xlink:href="#cart" />>
        <Menu.Item disabled>Export // CSV</Menu.Item>
      </Menu.Bar>
      <Card title='All "open" orders'>
        <table>
          <tbody>
            {orders.map((order) => (
              <OrderRow
                key={order.id}
                order={order}
                selected={order.id === selected}
                onSelect={setSelected}
              />
            ))}
          </tbody>
        </table>
        <a href="/help">https://{host}//help/*</a>
        {selected ? <button onClick={() => setSelected(null)}>Clear</button> : null}
      </Card>
    </>
  );
}
