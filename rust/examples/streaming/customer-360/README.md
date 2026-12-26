# One document per customer, from database changes

`links:` in nq.yaml says how the tables relate; the query is the document.
The sources are logs of changes (rows inserted, updated, deleted); over
Postgres they would be `postgres://…` and the links its foreign keys.

    nq customer_docs
