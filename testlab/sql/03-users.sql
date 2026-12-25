-- `app` may do everything in the test schemas; `reader` sees two tables only.
SET NAMES utf8mb4;
CREATE USER app IDENTIFIED BY 'lab-app-password';
GRANT ALL ON shop.* TO app;
GRANT ALL ON billing.* TO app;
GRANT ALL ON lab.* TO app;
GRANT ALL ON `large\_%`.* TO app;
CREATE USER reader IDENTIFIED BY 'lab-reader-password';
GRANT SELECT ON shop.customers TO reader;
GRANT SELECT (id, status) ON shop.orders TO reader;
