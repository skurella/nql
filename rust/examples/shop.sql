-- A small shop: the data set of the database documentation.
-- Runs as it is on SQLite and on Postgres:
--   sqlite3 shop.db < shop.sql
--   psql -d shop -f shop.sql

CREATE TABLE customers (
    id      INTEGER PRIMARY KEY,
    name    TEXT NOT NULL,
    country TEXT NOT NULL,
    email   TEXT,
    phone   TEXT,
    joined  DATE NOT NULL
);

CREATE TABLE products (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL,
    category TEXT NOT NULL,
    price    NUMERIC(8, 2) NOT NULL
);

CREATE TABLE employees (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    title      TEXT NOT NULL,
    manager_id INTEGER REFERENCES employees (id)
);

CREATE TABLE orders (
    id          INTEGER PRIMARY KEY,
    customer_id INTEGER NOT NULL REFERENCES customers (id),
    status      TEXT NOT NULL CHECK (status IN ('new', 'paid', 'shipped', 'cancelled')),
    placed_at   TIMESTAMP NOT NULL,
    shipped_at  TIMESTAMP
);

CREATE TABLE order_items (
    order_id   INTEGER NOT NULL REFERENCES orders (id),
    product_id INTEGER NOT NULL REFERENCES products (id),
    quantity   INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (order_id, product_id)
);

INSERT INTO customers (id, name, country, email, phone, joined) VALUES
    (1, 'Ada Byron',      'GB', 'ada@example.com',    '+44 20 7946 0001', '2024-01-15'),
    (2, 'Bruno Keller',   'DE', 'bruno@example.com',  NULL,               '2024-02-03'),
    (3, 'Chiara Rossi',   'IT', 'chiara@example.com', '+39 06 5550 0102', '2024-03-21'),
    (4, 'Dmitri Volkov',  'DE', NULL,                 NULL,               '2024-05-09'),
    (5, 'Élise Martin',   'FR', 'elise@example.com',  '+33 1 55 50 01 03', '2024-07-30'),
    (6, 'Farid Haddad',   'FR', 'farid@example.com',  NULL,               '2025-01-12');

INSERT INTO products (id, name, category, price) VALUES
    (1, 'Espresso beans 1kg', 'coffee',    18.50),
    (2, 'Filter beans 1kg',   'coffee',    16.00),
    (3, 'Decaf beans 500g',   'coffee',     9.75),
    (4, 'Green tea 100g',     'tea',        6.40),
    (5, 'Earl Grey 100g',     'tea',        5.90),
    (6, 'Moka pot',           'equipment', 32.00),
    (7, 'Hand grinder',       'equipment', 79.00),
    (8, 'Paper filters',      'equipment',  4.25);

INSERT INTO employees (id, name, title, manager_id) VALUES
    (1, 'Grace Lee',  'Managing director', NULL),
    (2, 'Hugo Brandt', 'Head of sales',    1),
    (3, 'Ines Duarte', 'Head of roasting', 1),
    (4, 'Jonas Berg',  'Sales',            2),
    (5, 'Kemi Adebayo', 'Sales',           2),
    (6, 'Luca Ferri',  'Roaster',          3);

INSERT INTO orders (id, customer_id, status, placed_at, shipped_at) VALUES
    (101, 1, 'shipped',   '2025-01-05 09:12:00', '2025-01-06 14:00:00'),
    (102, 2, 'shipped',   '2025-01-09 17:45:00', '2025-01-10 08:30:00'),
    (103, 1, 'shipped',   '2025-02-02 11:03:00', '2025-02-04 10:15:00'),
    (104, 3, 'cancelled', '2025-02-11 20:30:00', NULL),
    (105, 5, 'shipped',   '2025-02-20 08:00:00', '2025-02-20 16:20:00'),
    (106, 2, 'paid',      '2025-03-01 13:37:00', NULL),
    (107, 4, 'paid',      '2025-03-03 10:05:00', NULL),
    (108, 1, 'new',       '2025-03-04 19:22:00', NULL),
    (109, 5, 'shipped',   '2025-03-05 07:48:00', '2025-03-07 12:00:00'),
    (110, 3, 'new',       '2025-03-08 15:10:00', NULL);

INSERT INTO order_items (order_id, product_id, quantity) VALUES
    (101, 1, 2), (101, 8, 3),
    (102, 2, 1), (102, 6, 1),
    (103, 4, 4),
    (104, 7, 1),
    (105, 1, 1), (105, 5, 2), (105, 8, 1),
    (106, 3, 2),
    (107, 2, 5), (107, 7, 1),
    (108, 1, 3),
    (109, 6, 2), (109, 4, 1),
    (110, 5, 3), (110, 3, 1);
