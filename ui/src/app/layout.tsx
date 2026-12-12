import type { Metadata } from "next";
import { Geist_Mono, Inter } from "next/font/google";
import "./globals.css";
import { ThemeProvider } from "@/lib/theme";
import { AppShellGate } from "@/components/layout/AppShellGate";
import { GlobalErrorBoundary } from "@/components/layout/GlobalErrorBoundary";

// Inter with its optical-size axis: large headings get the tighter "Display" cut automatically.
const sans = Inter({
  variable: "--font-inter",
  subsets: ["latin"],
  axes: ["opsz"],
  display: "swap",
});

const mono = Geist_Mono({
  variable: "--font-geist-mono",
  subsets: ["latin"],
  display: "swap",
});

export const metadata: Metadata = {
  title: "Valori",
  description: "Verifiable memory system for AI agents",
  icons: { icon: "/logo.png" },
};

export default function RootLayout({
  children,
}: Readonly<{ children: React.ReactNode }>) {
  return (
    <html
      lang="en"
      /* Start in light — the inline script below immediately corrects to the
         stored preference before first paint, preventing flash of wrong theme. */
      className={`h-full light antialiased ${sans.variable} ${mono.variable}`}
      suppressHydrationWarning
    >
      <head>
        {/* FOUC prevention: runs synchronously before CSS is parsed.
            Reads localStorage and applies the correct class before React hydrates. */}
        <script
          dangerouslySetInnerHTML={{
            __html: `(function(){try{var t=localStorage.getItem('valori-theme');var d=!t?'light':(t==='system'?(window.matchMedia('(prefers-color-scheme:dark)').matches?'dark':'light'):t);document.documentElement.classList.remove('dark','light');document.documentElement.classList.add(d);document.documentElement.setAttribute('data-theme',d);}catch(e){}})();`,
          }}
        />
      </head>
      <body className="flex h-full overflow-hidden bg-background text-foreground">
        <ThemeProvider>
          <GlobalErrorBoundary>
            <AppShellGate>{children}</AppShellGate>
          </GlobalErrorBoundary>
        </ThemeProvider>
      </body>
    </html>
  );
}
