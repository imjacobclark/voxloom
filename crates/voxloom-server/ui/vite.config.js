import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { fileURLToPath, URL } from 'node:url'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  build: {
    cssCodeSplit: false,
    rollupOptions: { input: 'src/main.jsx', output: { entryFileNames: 'ui.js', assetFileNames: 'ui.[ext]' } }
  }
})
