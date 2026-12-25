-- Everything else that introspection must read, in `lab`.
SET NAMES utf8mb4;
CREATE VIEW lab.paid_orders AS SELECT id, total FROM shop.orders WHERE status = 'paid';
CREATE TABLE lab.stock (
  product_id BIGINT, warehouse_id BIGINT, qty INT, PRIMARY KEY (product_id, warehouse_id)
);
CREATE TABLE lab.stock_moves (
  id BIGINT PRIMARY KEY AUTO_INCREMENT, product_id BIGINT, warehouse_id BIGINT, delta INT,
  doubled INT GENERATED ALWAYS AS (delta * 2) VIRTUAL, hidden INT INVISIBLE,
  mood ENUM('ok','it''s bad','back\\slash','a,b') DEFAULT 'ok',
  KEY by_expression ((delta + 1)),
  CONSTRAINT fk_stock FOREIGN KEY (product_id, warehouse_id)
    REFERENCES lab.stock (product_id, warehouse_id)
);
CREATE TABLE lab.`MixedCase` (id INT PRIMARY KEY, `two words` INT, `größe` INT);
CREATE TABLE lab.audit (id BIGINT PRIMARY KEY AUTO_INCREMENT, note VARCHAR(100));

-- Values that are easy to damage.
CREATE TABLE lab.wide (
  id INT PRIMARY KEY, big BIGINT, ubig BIGINT UNSIGNED, dec_value DECIMAL(65,30), f FLOAT, d DOUBLE,
  t LONGTEXT, empty_text VARCHAR(10), nothing VARCHAR(10), raw BLOB, bits BIT(12), j JSON,
  day DATE, at DATETIME(6), stamp TIMESTAMP(3) NULL, tm TIME(6), y YEAR, e ENUM('x','y'), s SET('a','b')
);
SET time_zone = '+00:00';
INSERT INTO lab.wide VALUES
  (1, -9223372036854775808, 18446744073709551615,
   12345678901234567890123456789012345.123456789012345678901234567890, 0.1, 0.1,
   'Zeile 1\nZeile 2, "quoted"\t😀', '', NULL, x'00FF10', b'101010101010',
   '{"a": [1, 2.50, null], "b": "ü"}', '2026-02-28', '2026-02-28 23:59:59.123456',
   '2026-02-28 23:59:59.123', '-838:59:59.000000', 2026, 'y', 'a,b'),
  (2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL);

-- 0 to 99,999, for large results.
CREATE TABLE lab.numbers (n INT PRIMARY KEY);
SET SESSION cte_max_recursion_depth = 100000;
INSERT INTO lab.numbers
  WITH RECURSIVE r AS (SELECT 0 AS n UNION ALL SELECT n + 1 FROM r WHERE n < 99999) SELECT n FROM r;

DELIMITER //
CREATE PROCEDURE lab.refresh_totals(IN day DATE, INOUT done INT) COMMENT 'Adds up a day'
BEGIN
  SELECT COUNT(*) INTO done FROM shop.orders WHERE DATE(created_at) = day;
END//
CREATE FUNCTION lab.order_total(order_id BIGINT) RETURNS DECIMAL(10,2) READS SQL DATA
BEGIN
  RETURN (SELECT total FROM shop.orders o WHERE o.id = order_id);
END//
CREATE TRIGGER shop.orders_audit AFTER INSERT ON shop.orders FOR EACH ROW
  INSERT INTO lab.audit (note) VALUES (NEW.id)//
DELIMITER ;
