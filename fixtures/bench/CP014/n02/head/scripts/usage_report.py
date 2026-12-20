import csv
import sys


def summarize(rows):
    totals = {}
    for row in rows:
        totals[row["plan"]] = totals.get(row["plan"], 0) + float(row["size_mb"])
    return totals


if __name__ == "__main__":
    with open(sys.argv[1], newline="") as fh:
        for plan, total in sorted(summarize(csv.DictReader(fh)).items()):
            print(f"{plan}\t{total:.1f}")
