-- The PRD's test schemas.
SET NAMES utf8mb4;
CREATE DATABASE shop;
CREATE DATABASE billing;
CREATE DATABASE lab;

CREATE TABLE shop.customers (
  id BIGINT PRIMARY KEY AUTO_INCREMENT,
  name VARCHAR(100) NOT NULL COMMENT 'Full name',
  email VARCHAR(255)
) COMMENT 'People who buy';
CREATE TABLE shop.orders (
  id BIGINT PRIMARY KEY AUTO_INCREMENT,
  customer_id BIGINT NOT NULL,
  status ENUM('new','paid','sent') NOT NULL DEFAULT 'new',
  total DECIMAL(10,2),
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  KEY by_status (status, created_at),
  CONSTRAINT fk_orders_customer FOREIGN KEY (customer_id) REFERENCES shop.customers (id)
);
CREATE TABLE shop.products (
  id BIGINT PRIMARY KEY AUTO_INCREMENT,
  sku VARCHAR(40) NOT NULL UNIQUE,
  name VARCHAR(100) NOT NULL
);
CREATE TABLE shop.order_items (
  id BIGINT PRIMARY KEY AUTO_INCREMENT,
  order_id BIGINT NOT NULL,
  product_id BIGINT NOT NULL,
  qty INT NOT NULL DEFAULT 1,
  CONSTRAINT fk_items_order FOREIGN KEY (order_id) REFERENCES shop.orders (id),
  CONSTRAINT fk_items_product FOREIGN KEY (product_id) REFERENCES shop.products (id)
);
CREATE TABLE shop.`group` (id BIGINT PRIMARY KEY, name VARCHAR(100));
CREATE TABLE billing.invoices (
  id BIGINT PRIMARY KEY AUTO_INCREMENT,
  order_id BIGINT NOT NULL,
  amount DECIMAL(10,2) NOT NULL,
  CONSTRAINT fk_invoices_order FOREIGN KEY (order_id) REFERENCES shop.orders (id)
);

INSERT INTO shop.customers (id, name, email) VALUES
  (1, 'Example A', 'a@example.com'), (2, 'Example B', 'b@example.com'), (3, 'Example C', NULL);
INSERT INTO shop.products (id, sku, name) VALUES (1, 'P-1', 'Pen'), (2, 'P-2', 'Paper');
INSERT INTO shop.orders (id, customer_id, status, total, created_at) VALUES
  (1, 1, 'paid', 120.00, '2026-01-01 10:00:00'), (2, 2, 'new', 75.50, '2026-01-02 11:00:00'),
  (3, 3, 'sent', NULL, '2026-01-03 12:00:00');
INSERT INTO shop.order_items (order_id, product_id, qty) VALUES (1, 1, 2), (1, 2, 1), (2, 1, 5);
INSERT INTO billing.invoices (order_id, amount) VALUES (1, 120.00);
