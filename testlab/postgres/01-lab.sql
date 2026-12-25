-- What the database tests need, for every PostgreSQL since 9.0.
SET client_min_messages = warning;
SET standard_conforming_strings = on;
CREATE ROLE app LOGIN PASSWORD 'lab-app-password';
CREATE ROLE reader LOGIN PASSWORD 'lab-reader-password';
CREATE DATABASE lab OWNER app;
\connect lab app
SET client_min_messages = warning;
SET standard_conforming_strings = on;
CREATE SCHEMA shop;
CREATE SCHEMA billing;
CREATE TYPE shop.order_status AS ENUM ('new', 'paid', 'sent');
CREATE TABLE shop.customers (
  id bigserial PRIMARY KEY, name varchar(100) NOT NULL, email varchar(255)
);
COMMENT ON TABLE shop.customers IS 'People who buy';
COMMENT ON COLUMN shop.customers.name IS 'Full name';
CREATE TABLE shop.orders (
  id bigserial PRIMARY KEY,
  customer_id bigint NOT NULL CONSTRAINT fk_orders_customer REFERENCES shop.customers (id),
  status shop.order_status NOT NULL DEFAULT 'new',
  total numeric(10,2),
  created_at timestamp NOT NULL DEFAULT now()
);
CREATE INDEX by_status ON shop.orders (status, created_at);
CREATE INDEX by_day ON shop.orders ((created_at::date));
CREATE TABLE shop."group" (id bigint PRIMARY KEY, "Mixed Case" text);
CREATE TABLE billing.invoices (
  id bigserial PRIMARY KEY,
  order_id bigint NOT NULL CONSTRAINT fk_invoices_order REFERENCES shop.orders (id),
  amount numeric(10,2) NOT NULL
);
CREATE VIEW shop.paid_orders AS SELECT id, total FROM shop.orders WHERE status = 'paid';
CREATE FUNCTION shop.label(id bigint) RETURNS text LANGUAGE sql AS $$ SELECT 'n' || $1 $$;
CREATE FUNCTION shop.label(name text, OUT short text, OUT size int)
  LANGUAGE sql AS $$ SELECT substr($1, 1, 3), length($1) $$;
CREATE FUNCTION shop.touch() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$;
-- One name on two tables.
CREATE TRIGGER touched BEFORE INSERT ON shop.orders FOR EACH ROW EXECUTE PROCEDURE shop.touch();
CREATE TRIGGER touched AFTER UPDATE ON shop.customers FOR EACH ROW EXECUTE PROCEDURE shop.touch();
INSERT INTO shop.customers (name, email) VALUES
  ('Example A', 'a@example.com'), ('Example B', 'b@example.com'), ('Example C', NULL);
INSERT INTO shop.orders (customer_id, status, total) VALUES (1, 'paid', 120.00), (2, 'new', 75.50);
CREATE TABLE shop.numbers AS SELECT n FROM generate_series(0, 99999) AS n;
GRANT USAGE ON SCHEMA shop TO reader;
GRANT SELECT ON shop.customers TO reader;
