# Orders not shipped within 24 hours

`sla` gives each order its shipments of the day after payment; an order with
none keeps an empty list, so there is no outer join and no timer.
`late_orders` is the alert, `daily` the report per warehouse.
The view lists orders not shipped *yet*; with `final: true` (not yet in nq) it
would list one only once its day is over.

    nq late_orders
