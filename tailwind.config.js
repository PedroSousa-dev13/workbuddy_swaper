/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        ink: {
          950: "#070b10",
          900: "#0a1017",
          850: "#0d151e",
          800: "#111b26",
          750: "#152230",
          700: "#1a2a3b",
          600: "#24384d",
          500: "#39536b",
        },
        amber: {
          450: "#ffb454",
        },
        signal: {
          cyan: "#5ad1e6",
          green: "#3ddc97",
          red: "#ff6470",
          amber: "#ffb454",
          violet: "#b39cff",
        },
      },
      fontFamily: {
        sans: ["Segoe UI", "Inter", "system-ui", "-apple-system", "sans-serif"],
        mono: ["Cascadia Code", "JetBrains Mono", "Consolas", "ui-monospace", "monospace"],
      },
      boxShadow: {
        panel: "0 18px 50px rgba(0, 0, 0, 0.45)",
        glow: "0 0 0 1px rgba(255, 180, 84, 0.25), 0 0 24px rgba(255, 180, 84, 0.08)",
      },
      keyframes: {
        "fade-up": {
          "0%": { opacity: "0", transform: "translateY(6px)" },
          "100%": { opacity: "1", transform: "translateY(0)" },
        },
        "fade-in": {
          "0%": { opacity: "0" },
          "100%": { opacity: "1" },
        },
        "pulse-soft": {
          "0%, 100%": { opacity: "1" },
          "50%": { opacity: "0.45" },
        },
        shimmer: {
          "0%": { backgroundPosition: "-200% 0" },
          "100%": { backgroundPosition: "200% 0" },
        },
      },
      animation: {
        "fade-up": "fade-up 180ms ease-out both",
        "fade-in": "fade-in 140ms ease-out both",
        "pulse-soft": "pulse-soft 1.6s ease-in-out infinite",
        shimmer: "shimmer 1.8s linear infinite",
      },
    },
  },
  plugins: [],
};
