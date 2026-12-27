/**
 * Runs the SQL the tour shows beside a query in PostgreSQL (PGlite), over the
 * sample catalog's rows as flat tables, and checks that it gives the query's
 * result. Both also get a customer without orders, whom an inner join or an
 * aggregate over no rows would treat differently.
 *
 * Run with `npm test`.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { before, test } from "node:test";

import { PGlite } from "@electric-sql/pglite";

import { compilerBridge, runQueryIn } from "../lib/nqlCompilerClient.ts";
import { loadWithBridge } from "../scripts/nqlNode.mjs";

const tour = JSON.parse(readFileSync(new URL("../lib/tourExamples.json", import.meta.url), "utf8"));
const examples = tour.parts
  .flatMap((part) => part.steps.flatMap((step) => step.examples))
  .filter((example) => example.sql !== undefined);

const NUMERIC = 1700;
const ADD_CUSTOMER_WITHOUT_ORDERS = `
from sample_catalog import CUSTOMERS

CUSTOMERS.append({
    "id": 4, "name": "Dave", "email": "dave@example.com", "country": "FR",
    "phone": None, "orders": [],
})
`;

let pyodide;
let db;

before(async () => {
  pyodide = await loadWithBridge(compilerBridge);
  pyodide.runPython(ADD_CUSTOMER_WITHOUT_ORDERS);
  db = new PGlite({ parsers: { [NUMERIC]: Number } });
  await createFlatTables(resultOf("customers"));
});

function resultOf(query) {
  const response = runQueryIn(pyodide, query);
  assert(response.ok, `the query runs: ${query}`);
  return response.result;
}

async function createFlatTables(customers) {
  await db.exec(`
    CREATE TABLE customers (id int PRIMARY KEY, name text, email text, country text, phone text);
    CREATE TABLE orders (id int PRIMARY KEY, customer_id int, created text, status text);
    CREATE TABLE items (order_id int, name text, quantity int, price float8, discount float8);
    CREATE TABLE shipments (order_id int, carrier text, cost float8);
  `);
  const insert = (table, row) => {
    const places = Object.keys(row).map((_, i) => `$${i + 1}`);
    return db.query(`INSERT INTO ${table} (${Object.keys(row)}) VALUES (${places})`, Object.values(row));
  };
  let orderId = 0;
  for (const { orders, ...customer } of customers) {
    await insert("customers", customer);
    for (const { items, shipments, ...order } of orders) {
      orderId += 1;
      await insert("orders", { id: orderId, customer_id: customer.id, ...order });
      for (const item of items) await insert("items", { order_id: orderId, ...item });
      for (const shipment of shipments) await insert("shipments", { order_id: orderId, ...shipment });
    }
  }
}

const isStruct = (value) => value !== null && typeof value === "object" && !Array.isArray(value);

/** The rows SQL gives for an NQL result: `customers.orders` is a table of its own there. */
function rowsOf(result) {
  const elements = Array.isArray(result) ? result : [result];
  return elements.map((element) => {
    if (!isStruct(element)) return { value: element };
    const { orders, ...columns } = element;
    return columns;
  });
}

function onlyColumn(row) {
  const values = Object.values(row);
  assert.equal(values.length, 1, "one column for a plain value");
  return { value: values[0] };
}

// SQL gives no row order without ORDER BY.
const unordered = (rows) => rows.map((row) => JSON.stringify(row)).sort();

test("some tour examples have SQL", () => assert.notEqual(examples.length, 0));

for (const { query, sql } of examples) {
  test(`SQL of ${JSON.stringify(query)}`, async () => {
    const result = resultOf(query);
    const { rows } = await db.query(sql);
    // A list of plain values has no field name to match the column's.
    const isPlain = !isStruct(Array.isArray(result) ? result[0] : result);
    const sqlRows = isPlain ? rows.map(onlyColumn) : rows;
    assert.deepEqual(unordered(sqlRows), unordered(rowsOf(result)));
  });
}
