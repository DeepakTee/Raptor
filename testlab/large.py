"""Writes SQL for 5,000 tables with 100,000 columns, the same on every run."""

import random

WORDS = """account address audit batch billing campaign cart category channel city contact
contract country coupon customer delivery device discount event group inventory invoice item
ledger location message order partner payment price product profile refund region report session
shipment supplier ticket vendor""".split()
ENDINGS = "name type status code total count created_at updated_at note amount url hash".split()
TYPES = ["BIGINT", "VARCHAR(255)", "DATETIME", "DECIMAL(12,4)", "INT", "ENUM('new','open','done')"]

random.seed(24301)
names = [f"{random.choice(WORDS)}_{random.choice(WORDS)}_{n:04}" for n in range(5000)]


def schema(number):
    """large_0 holds 4,000 of the tables and four others 250 each."""
    return f"large_{0 if number < 4000 else 1 + (number - 4000) // 250}"


print("SET foreign_key_checks = 0;")
for number in range(5):
    print(f"CREATE DATABASE large_{number};")
for number, name in enumerate(names):
    count = 10 + number // 2 % 21 if number % 2 == 0 else 30 - number // 2 % 21
    parts = ["id BIGINT PRIMARY KEY"]
    for at in range(1, count):
        if at <= 2:
            target = random.randrange(5000)
            word = names[target].split("_")[0]
            parts.append(f"{word}_{at}_id BIGINT")
            parts.append(
                f"FOREIGN KEY ({word}_{at}_id) REFERENCES {schema(target)}.{names[target]} (id)"
            )
        else:
            column = f"{random.choice(WORDS)}_{random.choice(ENDINGS)}_{at}"
            parts.append(f"{column} {random.choice(TYPES)} COMMENT 'Column {at}'")
    print(f"CREATE TABLE {schema(number)}.{name} ({', '.join(parts)});")
