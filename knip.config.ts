import type { KnipConfig } from 'knip'
import { parse } from 'vue/compiler-sfc'

const config: KnipConfig = {
  entry: [
    'src/main.ts',
    'scripts/check-changelog-length.mjs',
  ],
  project: [
    'src/**/*.{ts,vue}',
    'scripts/**/*.{js,mjs,ts}',
  ],
  ignore: [
    // Tauri Specta 自动生成的绑定文件
    'src/bindings.ts',
  ],
  ignoreExportsUsedInFile: true,
  ignoreDependencies: [
    // 开发期 MCP Bridge 工具，通过 tauri.mcp.conf.json / 外部 MCP 客户端调用，不在前端源码直接 import
    '@hypothesi/tauri-mcp-server',
  ],
  compilers: {
    vue: (text: string, filename: string) => {
      const { descriptor } = parse(text, { filename })
      const scripts: string[] = []
      if (descriptor.script?.content) scripts.push(descriptor.script.content)
      if (descriptor.scriptSetup?.content) scripts.push(descriptor.scriptSetup.content)
      return scripts.join('\n')
    },
  },
}

export default config
