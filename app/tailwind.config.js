/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  darkMode: "class",
  theme: {
    extend: {
      fontFamily: {
        sans: [
          "-apple-system",
          "BlinkMacSystemFont",
          "SF Pro Display",
          "SF Pro Text",
          "Inter",
          "PingFang SC",
          "Segoe UI",
          "Microsoft YaHei",
          "system-ui",
          "sans-serif",
        ],
        mono: ["SF Mono", "Cascadia Code", "SFMono-Regular", "Consolas", "monospace"],
      },
      colors: {
        ink: {
          950: "#0b1120",
          900: "#0f172a",
          800: "#1e293b",
          700: "#334155",
        },
      },
      borderRadius: {
        "mac-control": "8px",
        "mac-panel": "10px",
        "mac-window": "12px",
      },
      boxShadow: {
        card: "0 2px 10px -2px rgba(15, 23, 42, 0.06), 0 12px 32px -14px rgba(15, 23, 42, 0.14)",
        float: "0 12px 40px -12px rgba(15, 23, 42, 0.2), 0 2px 10px -2px rgba(15, 23, 42, 0.06)",
      },
    },
  },
  plugins: [],
};
