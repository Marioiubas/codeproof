import { placeOrder } from "../checkout";
import * as inventory from "../inventory";
import * as payments from "../payments";
import * as mailer from "../mailer";
import * as orders from "../orders-repo";

jest.mock("../inventory");
jest.mock("../payments");
jest.mock("../mailer");
jest.mock("../orders-repo");

test("placeOrder reserves, charges, saves and emails", async () => {
  jest.mocked(inventory.reserve).mockResolvedValue({ reservationId: "r-1" });
  jest.mocked(payments.charge).mockResolvedValue({ chargeId: "ch-1", status: "succeeded" });
  jest.mocked(orders.save).mockResolvedValue({ id: "o-1" });
  jest.mocked(mailer.sendReceipt).mockResolvedValue(undefined);

  await placeOrder({ customerId: "c-1", sku: "SKU-9", quantity: 2 });

  expect(inventory.reserve).toHaveBeenCalledWith("SKU-9", 2);
  expect(payments.charge).toHaveBeenCalledWith("c-1", expect.any(Number));
  expect(orders.save).toHaveBeenCalled();
  expect(mailer.sendReceipt).toHaveBeenCalledWith("c-1", "o-1");
});
