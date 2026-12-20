import { parseInvoiceCsv } from "../src/csv";

xdescribe("parseInvoiceCsv", () => {
  it("parses quoted fields with embedded commas", () => {
    const rows = parseInvoiceCsv('id,desc\n1,"bolts, M4"\n');
    expect(rows).toEqual([{ id: "1", desc: "bolts, M4" }]);
  });

  it("rejects rows with a missing id column", () => {
    expect(() => parseInvoiceCsv("desc\nbolts\n")).toThrow(/missing column: id/);
  });
});
