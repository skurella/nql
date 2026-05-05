import type { Metadata } from "next";

import "@/app/globals.css";

export const metadata: Metadata = {
  title: "NQL Playground",
  description: "Run NQL queries against the sample catalog.",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>{children}</body>
    </html>
  );
}
