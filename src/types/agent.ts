export interface AgentEntityRefSeed {
  kind: 'source' | 'release'
  id: number
}

export interface AgentWorkspaceSeed {
  entities?: AgentEntityRefSeed[]
  /** 预填到输入框的文本（如划词右键「发送选中文本到 Agent」时的引用片段）。 */
  text?: string
}
