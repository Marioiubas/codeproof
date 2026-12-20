import csv


def export_fees(rows, path):
    with open(path, "w", newline="") as fh:
        writer = csv.writer(fh)
        writer.writerow(["invoice", "fee"])
        for invoice, fee in rows:
            writer.writerow([invoice, f"{fee:.2f}"])
