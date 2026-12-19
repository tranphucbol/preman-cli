-- The shop every SQL suite reads. It is plain SQL that SQLite, MySQL, TiDB and Postgres all take,
-- so a live check seeds its own server from it. shop.db is this file built for SQLite:
--   rm -f shop.db && sqlite3 shop.db < seed.sql
DROP TABLE IF EXISTS orders;
CREATE TABLE orders (
  id INTEGER PRIMARY KEY,
  merchant_id INTEGER NOT NULL,
  status VARCHAR(16) NOT NULL,
  amount DECIMAL(14, 2) NOT NULL,
  note VARCHAR(64),
  created_at DATE NOT NULL
);
INSERT INTO orders (id, merchant_id, status, amount, note, created_at) VALUES
  (1001, 1207, 'paid', 150000.00, NULL, '2026-12-01'),
  (1002, 1207, 'paid', 89000.50, 'gift wrap', '2026-12-02'),
  (1003, 1207, 'refunded', 42000.00, NULL, '2026-12-03'),
  (1004, 1311, 'paid', 1250000.00, NULL, '2026-12-03'),
  (1005, 1207, 'pending', 12000.00, 'retry card', '2026-12-04'),
  (1006, 1311, 'pending', 640000.00, NULL, '2026-12-05');
