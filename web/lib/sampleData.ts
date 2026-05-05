import type { SchemaEntry } from "@/lib/types";

export const schemaEntries: SchemaEntry[] = [
  {
    name: "books",
    type: "list of {title: text, author: text, year: int, price: float, pages: int, rating: float}",
    examples: [
      "books{title, price}",
      "books{*, discounted: price * (1 - store.discount_rate)}",
      "books{title, value_score: pages * rating}",
      "books{meta: {title, stats: {pages, rating}}}",
    ],
  },
  {
    name: "store",
    type: "{name: text, city: text, discount_rate: float, membership_fee: float}",
    examples: [
      "store{name, city}",
      "store{breakeven_books: membership_fee / (price * discount_rate)}",
    ],
  },
];
