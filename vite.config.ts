import { vlyPlugin } from "@vly-ai/integrations";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import path from "path";
import { defineConfig } from "vite";

// https://vite.dev/config/
export default defineConfig({
  plugins: [vlyPlugin(), react(), tailwindcss()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  build: {
    // Enable source maps for better debugging (disable in production if needed)
    sourcemap: false,
    // Optimize chunk splitting
    rollupOptions: {
      output: {
        // Vendor chunks by package path, so the split keeps working when
        // dependencies are added or removed (a hand-written package list goes
        // stale silently).
        manualChunks(id: string) {
          const marker = 'node_modules/';
          if (!id.includes(marker)) return undefined;
          const pkg = id.slice(id.lastIndexOf(marker) + marker.length);
          if (
            pkg.startsWith('react-hook-form') ||
            pkg.startsWith('@hookform/') ||
            pkg === 'zod' ||
            pkg.startsWith('zod/')
          ) {
            return 'forms';
          }
          if (
            pkg === 'react' ||
            pkg.startsWith('react/') ||
            pkg.startsWith('react-dom') ||
            pkg.startsWith('react-router') ||
            pkg.startsWith('scheduler')
          ) {
            return 'react-vendor';
          }
          if (pkg.startsWith('convex') || pkg.startsWith('@convex-dev/')) {
            return 'convex-vendor';
          }
          if (pkg.startsWith('@radix-ui/')) return 'radix-ui';
          if (
            pkg.startsWith('framer-motion') ||
            pkg.startsWith('motion-dom') ||
            pkg.startsWith('motion-utils')
          ) {
            return 'framer-motion';
          }
          if (pkg.startsWith('recharts') || pkg.startsWith('d3-')) return 'charts';
          return undefined;
        },
        // Optimize chunk size
        chunkFileNames: 'assets/[name]-[hash].js',
        entryFileNames: 'assets/[name]-[hash].js',
        assetFileNames: 'assets/[name]-[hash].[ext]',
      },
    },
    // Trip a warning before a chunk gets genuinely large
    chunkSizeWarningLimit: 600,
    // Modern, but still parseable by the Tauri webviews (esnext can emit
    // syntax older WebKitGTK builds reject)
    target: 'es2022',
    // Minify options - using esbuild (faster than terser)
    minify: 'esbuild',
  },
  // Optimize dependencies
  optimizeDeps: {
    include: [
      'react',
      'react-dom',
      'react-router',
      '@convex-dev/auth/react',
    ],
  },
  // Performance hints
  server: {
    // Dev-server host allowlist, supplied per environment (never hardcoded).
    // Vite only honours __VITE_ADDITIONAL_SERVER_ALLOWED_HOSTS when this is an
    // array, so keep the array and let the env var (single host) extend it.
    allowedHosts: (process.env.VITE_ALLOWED_HOSTS ?? "")
      .split(",")
      .map((h) => h.trim())
      .filter(Boolean),
    // Keep HMR on, but disable full-screen error overlay
    hmr: {
      overlay: false,
    },
  },
});
