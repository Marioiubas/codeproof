import csv
import sys


def summarize(rows):
    totals = {}
    for row in rows:
        totals[row["plan"]] = totals.get(row["plan"], 0) + float(row["size_mb"])
    return totals


if __name__ == "__main__":
    for plan, total in summarize(csv.DictReader(open(sys.argv[1]))).items():
        print(plan, total)
