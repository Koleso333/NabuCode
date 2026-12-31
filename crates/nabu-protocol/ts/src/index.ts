// Mirrors crates/nabu-protocol.

export const protocolVersion = 1

export type ServerInfo = { name: string; version: string; protocol: number }

export type Model = {
  id: string
  name: string
  family: string
  efforts: string[]
  context: number
  output: number
  images: boolean
  fast: boolean
  /** An older model, listed apart from the current ones. */
  older: boolean
}

export type Provider = { id: string; name: string; models: Model[]; custom?: boolean }

export type ProviderProtocol = "openAiChat" | "openAiResponses" | "anthropicMessages" | "gemini"
export type CustomKind = "auto" | "standard" | "advanced"
/** A limit of 0 is unknown. `input`: most tokens a request may send, when below the context. */
export type CustomModel = {
  id: string
  name: string
  context: number
  input: number
  output: number
  images: boolean
  efforts: string[]
  protocol?: ProviderProtocol
}
/** `id` is empty for a new provider: the server makes one from the name. */
export type CustomProviderConfig = {
  id: string
  name: string
  kind: CustomKind
  protocol: ProviderProtocol
  baseUrl: string
  smartRouting: boolean
  models: CustomModel[]
  headers: Record<string, string>
}
/** A saved key, never sent back whole; `hint` is its start and end. */
export type CustomKey = { id: string; hint: string; status: AccountStatus }
export type CustomProvider = CustomProviderConfig & { keys: CustomKey[] }
export type CustomKeyInput = { type: "keep" | "value"; value: string }
/** Without `protocol` the server finds it; `provider` lends its saved key when `key` is empty. */
export type ProbeCustomProvider = { provider?: string; baseUrl: string; key?: string; protocol?: ProviderProtocol; headers: Record<string, string> }
/** `baseUrl`: the address to save, which may differ from the typed one. */
export type CustomProbe = { protocol: ProviderProtocol; baseUrl: string; models: CustomModel[] }

export type AccountStatus =
  | { state: "unchecked" }
  | { state: "checking" }
  | { state: "work" }
  | { state: "limit"; message: string }
  | { state: "verification" }
  | { state: "error"; message: string }

export type Quota = { family: string; remaining: number; reset: string | null }
export type Credits = { remaining: number; total: number; reset?: string }
export type CoArenaQuota = { totalUsd: number; usedUsd: number; remainingUsd: number; reset: string | null; partial: boolean }

/** `key`: stable local id, never a credential; proxy assignments use it. */
export type Account = { email: string; id?: string; key?: string; usage?: UsageBar[]; maxCredits?: number; tier: string | null; status: AccountStatus; enabled: boolean }

export type ProxyMode = "auto" | "manual" | "profiles"
/**
 * The password never leaves the server; `hasPassword` says one is saved. The profile "main" can't be deleted;
 * `direct`: it has no proxy yet, and once one is set it never goes direct again.
 */
export type ProxyProfile = { id: string; name: string; protocol: "http" | "https" | "socks5"; host: string; port: number; username: string; hasPassword: boolean; direct: boolean }
/** No `id`: a new profile. No `password`: the saved one stays; an empty one removes it. */
export type ProxyProfileInput = { id?: string; name: string; protocol: string; host: string; port: number; username: string; password?: string; direct?: boolean }
/** `assignments`: "*", a provider or "provider/account key" to a profile id; the most specific wins, "*" is always set in profiles mode. */
/** `blocked`: all traffic is off, except updates of NabuCode itself. */
export type ProxySettings = { mode: ProxyMode; host: string; port: number; profiles: ProxyProfile[]; assignments: Record<string, string>; blocked: boolean }

export type ProviderAuth = "account" | "key" | "custom"
/** `accounts`: accounts or keys added; a custom provider counts as one. `failed`: every turned-on account or key ended with an error. */
export type ProviderEntry = { id: string; name: string; auth: ProviderAuth; accounts: number; enabled: boolean; failed: boolean; loading: boolean }
/**
 * One bar of a provider's usage. `share`: `used` of `total` = 1; `label` is the provider's own window or family name.
 * `idle`: the window starts with the first request. `partial`: some keys weren't checked, so the sum is short.
 */
/** Estimated tokens of the next request by kind; deferred tools are not in it until loaded. `limit` is `model`'s window in this session. */
export type ContextParts = { system: number; tools: number; messages: number; deferred: number; model?: ModelRef; limit?: number }

export type UsageBar = {
  label: string | null
  unit: "share" | "credits" | "usd"
  used: number
  total: number
  reset: string | null
  idle: boolean
  partial: boolean
}


// Sessions and messages keep the field names the UI renders them with.

export type Session = {
  id: string
  directory: string
  title: string
  time: { created: number; updated: number; archived?: number }
  /** The session whose agent started this one as a subagent. */
  parentID?: string
  compactions?: SessionCompaction[]
  /** No project: `directory` is the session's own folder. */
  noProject?: boolean
  /** Never saved; ends when the connection that made it closes. */
  temporary?: boolean
  /** Rolled back and can be restored until the next message: messages of the person and restored files. */
  undone?: { messages: number; files: number }
}

/** A file the agent changed after the message a chat rolls back to. */
export type RolledFile = {
  filePath: string
  relativePath: string
  /** `add`: the agent made it, a rollback deletes it. */
  type: "add" | "update"
  patch: string
  additions: number
  deletions: number
  /** Changed by someone else in the same place since: a rollback leaves it as it is. */
  kept?: boolean
}

export type SessionCompaction = {
  id: string
  afterMessageID: string
  time: number
  automatic: boolean
  model: ModelRef
  modelName: string
  tokensBefore: number
  tokensAfter: number
  /** The person stopped it before it finished: no tokens were saved. */
  stopped?: boolean
}

export type CompactionPhase = "waiting" | "streaming"
export type SessionStatus =
  | { type: "idle" }
  | { type: "busy"; compaction?: CompactionPhase }
  | { type: "retry"; attempt: number; message: string; next: number }

export type ModelKey = { providerID: string; modelID: string }
export type ModelRef = { providerID: string; modelID: string; variant?: string; fast?: boolean }

export type CompactionSettings = {
  auto: boolean
  threshold: number
  customModel: boolean
  model?: ModelRef
}

export type UserMessage = {
  id: string
  sessionID: string
  role: "user"
  time: { created: number }
  agent: string
  model: ModelRef
}

export type MessageError = {
  name: "APIError" | "MessageAbortedError" | "UnknownError"
  data: { message: string; details?: ErrorDetails }
}

export type ErrorReason = "blocked" | "cut" | "network" | "limit" | "overloaded" | "auth" | "billing" | "permission" | "notFound" | "invalid" | "tooLarge" | "server" | "timeout" | "noAccount" | "other"

/** Everything known about a failed request; what the provider did not send is absent. */
export type ErrorDetails = {
  reason: ErrorReason
  /** Email or the end of the key the request went with. */
  account?: string
  status?: number
  code?: string
  requestID?: string
  /** Requests sent for this step, when there was more than one. */
  attempts?: number
  /** Milliseconds from the request to the failure. */
  elapsed?: number
  /** The provider's answer without secrets; for a broken stream, the last thing it sent. */
  body?: string
  /** Why each account of the provider could not take the request. */
  accounts?: RefusedAccount[]
}

export type RefusedAccount = {
  name: string
  why: "disabled" | "unchecked" | "verification" | "noModel" | "noEffort" | "noCredits" | "limit" | "error"
  message?: string
}

export type AssistantMessage = {
  id: string
  sessionID: string
  role: "assistant"
  parentID: string
  providerID: string
  modelID: string
  variant?: string
  agent: string
  time: { created: number; completed?: number }
  error?: MessageError
  tokens: { input: number; output: number; reasoning: number; cache: { read: number; write: number } }
  cost: number
  finish?: string
}

export type Message = UserMessage | AssistantMessage

type TextBody = {
  id: string
  sessionID: string
  messageID: string
  text: string
  time?: { start: number; end?: number }
  /** Written by the server for the model; not shown. */
  synthetic?: boolean
}

/** An attachment; `url` is a `data:` URL with the file itself. */
export type FilePart = {
  id: string
  sessionID: string
  messageID: string
  type: "file"
  mime: string
  filename?: string
  url: string
}

type Input = Record<string, unknown>
type Span = { start: number; end?: number }

export type ToolState =
  | { status: "pending"; input: Input; raw: string }
  | { status: "running"; input: Input; time: Span; metadata?: Input }
  | {
      status: "completed"
      input: Input
      output: string
      attachments?: Omit<FilePart, "type">[]
      title: string
      metadata: Input
      time: Span
    }
  | { status: "error"; input: Input; error: string; time: Span }

/** One tool call and, once it ran, its result. */
export type ToolPart = {
  id: string
  sessionID: string
  messageID: string
  type: "tool"
  callID: string
  tool: string
  state: ToolState
  args: string
}

/** Repeats of a failed request; stays in history once a request went through. */
export type RetryPart = {
  id: string
  sessionID: string
  messageID: string
  type: "retry"
  attempt: number
  /** Absent when the attempts are unlimited. */
  max?: number
  /** Status code and the provider's text. */
  error: string
  /** When the next attempt goes, while waiting for it. */
  next?: number
}

/** A skill marked in the person's message, with its text as sent; `path` is the skill's folder, `at` says it was marked with `@`. */
export type SkillPart = { id: string; sessionID: string; messageID: string; type: "skill"; name: string; at?: boolean; path: string; body: string }
/** A command that ran before its message was sent, kept where the person put it. */
export type CommandPart = { id: string; sessionID: string; messageID: string; type: "command"; name: string }

export type Part = (TextBody & { type: "text" }) | (TextBody & { type: "reasoning" }) | FilePart | ToolPart | RetryPart | SkillPart | CommandPart

export type MessageWithParts = { info: Message; parts: Part[] }

/** `more`: older messages are left. Kept attachments come as `/file?…` links without the token. */
export type MessagePage = { messages: MessageWithParts[]; more: boolean }

/** `branch` is the checked-out one, or `detached at <hash>`; absent outside git. */
export type Project = { path: string; name: string; branch?: string | null }

export type FileEntry = { name: string; dir: boolean; ignored: boolean }

/** `M` changed, `A` added, `U` untracked, `D` deleted, `R` renamed; paths relative to the project. */
export type GitChange = { path: string; status: "M" | "A" | "U" | "D" | "R"; additions: number; deletions: number }

export type Prompt = {
  sessionID: string
  messageID: string
  agent: string
  model: ModelRef
  parts: PromptPart[]
}

/** Marks sit where the person put them; the server runs a message's one command first, the rest waits for it in the queue. */
export type PromptPart =
  | { type: "text"; id: string; text: string }
  | { type: "file"; id: string; mime: string; filename?: string; url: string }
  | { type: "skill"; id: string; name: string; at?: boolean }
  | { type: "command"; id: string; name: string }

export type SkillHarness = "nabucode" | "claude" | "codex"
export type SkillScope = "project" | "global" | "synced"
/** The order of sources says whose skill wins when names repeat. */
export type SkillSource = { harness: SkillHarness; scope: SkillScope; enabled: boolean }
/** `path` is the SKILL.md, or the file of an old Claude Code command. */
export type SkillInfo = { name: string; description: string; described: boolean; preview: string; enabled: boolean; path: string; harness: SkillHarness; scope: SkillScope }
export type CommandInfo = { name: string; description: string }

export type QuestionOption = { label: string; description: string }

export type Question = { question: string; header: string; options: QuestionOption[]; multiple?: boolean }

/** Questions an `ask` call puts to the user; the turn waits for the answers. */
export type QuestionRequest = {
  id: string
  sessionID: string
  questions: Question[]
  tool: { messageID: string; callID: string }
}

type Done = Record<string, never>

/** A shell installed on the server machine. */
/** `number` is the tab title number: the lowest free one in the project folder. */
export type TerminalInfo = { id: string; number: number }

/** `id` is the DevTools target; `number` is how the chat's model knows the tab; `favicon` is a `data:` URL. */
export type BrowserStored = { cache: boolean; sites: boolean }
export type ChromeExtension = { connected: boolean; version: string | null; folder: string | null }
export type BrowserTab = { id: string; number: number; title: string; url: string; favicon: string | null; loading: boolean }

export type Shell = {
  id: string
  name: string
  /** The shell colors what is typed, and NabuCode can turn it off. */
  highlight: boolean
}

export type Requests = {
  deepAiAccounts: { params: undefined; result: Account[] }
  deepAiCredits: { params: undefined; result: Credits | null }
  deepAiLogin: { params: undefined; result: { url: string } }
  deepAiRemove: { params: { email: string; id?: string }; result: Done }
  deepAiRemoveAll: { params: undefined; result: Done }
  deepAiCheckAll: { params: undefined; result: Done }
  workBuddyAccounts: { params: undefined; result: Account[] }
  workBuddyCredits: { params: undefined; result: Credits | null }
  workBuddyLogin: { params: undefined; result: { url: string } }
  workBuddyRemove: { params: { email: string }; result: Done }
  workBuddyRemoveAll: { params: undefined; result: Done }
  workBuddyCheckAll: { params: undefined; result: Done }
  serverInfo: { params: undefined; result: ServerInfo }
  providers: { params: undefined; result: Provider[] }
  providerCatalog: { params: undefined; result: ProviderEntry[] }
  setProviderEnabled: { params: { provider: string; enabled: boolean }; result: Done }
  providerAccounts: { params: { provider: string }; result: Account[] }
  providerUsage: { params: { provider: string }; result: UsageBar[] }
  /** Fresh quotas of one account, or of all with no `id` (ChatGPT). */
  providerRefreshQuota: { params: { provider: string; id?: string }; result: Done }
  proxySettings: { params: undefined; result: ProxySettings }
  /** Manual mode uses `host` and `port`. */
  proxySetMode: { params: { mode: ProxyMode; host: string; port: number }; result: ProxySettings }
  proxySaveProfile: { params: ProxyProfileInput; result: ProxySettings }
  /** Refused while something is assigned to the profile. */
  proxyDeleteProfile: { params: { id: string }; result: ProxySettings }
  /** An empty `id` drops the assignment. */
  proxyAssign: { params: { scope: string; id: string }; result: ProxySettings }
  proxyTest: { params: { id: string }; result: { ip: string; ms: number } }
  /** Turning traffic off stops running sessions; turning it on checks the providers again. */
  proxySetBlocked: { params: { blocked: boolean }; result: ProxySettings }
  sessionContext: { params: { sessionID: string }; result: ContextParts }
  providerLogin: { params: { provider: string; language?: string; timezone?: string; colors?: { background: string; text: string } }; result: { url: string } }
  providerLoginCancel: { params: { provider: string }; result: Done }
  providerLoginFinish: { params: { provider: string; code: string }; result: Done }
  providerImportCookies: { params: { provider: string; cookie: string }; result: Done }
  providerAddKeys: { params: { provider: string; keys: string[] }; result: Done }
  providerRemove: { params: { provider: string; email: string; id?: string }; result: Done }
  providerSetAccountEnabled: { params: { provider: string; email: string; id?: string; enabled: boolean }; result: Done }
  providerRemoveAll: { params: { provider: string }; result: Done }
  /** The account's verification QR (base64 PNG, empty until shown); starts the verification when it is not running. */
  providerVerification: { params: { provider: string; email: string }; result: { qr: string } }
  providerCheckAll: { params: { provider: string }; result: Done }
  providerCheckAccount: { params: { provider: string; email: string; id?: string }; result: Done }
  providerPreferFree: { params: { provider: string }; result: boolean }
  setProviderPreferFree: { params: { provider: string; enabled: boolean }; result: Done }
  hiddenModels: { params: undefined; result: ModelKey[] }
  setModelsHidden: { params: { models: ModelKey[]; hidden: boolean }; result: Done }
  customProvider: { params: { id: string }; result: CustomProvider }
  saveCustomProvider: { params: CustomProviderConfig & { keys: CustomKeyInput[]; edit: boolean }; result: Done }
  removeCustomProvider: { params: { id: string }; result: Done }
  probeCustomProvider: { params: ProbeCustomProvider; result: CustomProbe }
  checkCustomKeys: { params: { id: string }; result: Done }
  antigravityAccounts: { params: undefined; result: Account[] }
  antigravityLogin: { params: undefined; result: { url: string } }
  antigravityRemove: { params: { email: string }; result: Done }
  antigravityRemoveAll: { params: undefined; result: Done }
  antigravityRefresh: { params: undefined; result: Done }
  antigravityCheckAll: { params: undefined; result: Done }
  antigravityQuota: { params: undefined; result: Quota[] }
  antigravityPreferFree: { params: undefined; result: boolean }
  setAntigravityPreferFree: { params: { enabled: boolean }; result: Done }
  claudeAccounts: { params: undefined; result: Account[] }
  claudeQuota: { params: undefined; result: Quota[] }
  claudeLogin: { params: undefined; result: { url: string } }
  claudeLoginFinish: { params: { code: string }; result: Done }
  claudeRemove: { params: { email: string }; result: Done }
  claudeRemoveAll: { params: undefined; result: Done }
  claudeCheckAll: { params: undefined; result: Done }
  chatGptAccounts: { params: undefined; result: Account[] }
  chatGptQuota: { params: undefined; result: Quota[] }
  chatGptLogin: { params: undefined; result: { url: string } }
  chatGptImportAuth: { params: { path: string }; result: Done }
  chatGptRemove: { params: { email: string }; result: Done }
  chatGptRemoveAll: { params: undefined; result: Done }
  chatGptCheckAll: { params: undefined; result: Done }
  chatGptPreferFree: { params: undefined; result: boolean }
  setChatGptPreferFree: { params: { enabled: boolean }; result: Done }
  grokAccounts: { params: undefined; result: Account[] }
  grokQuota: { params: undefined; result: Quota[] }
  grokLogin: { params: undefined; result: { url: string } }
  grokRemove: { params: { email: string }; result: Done }
  grokRemoveAll: { params: undefined; result: Done }
  grokCheckAll: { params: undefined; result: Done }
  zCodeAccounts: { params: undefined; result: Account[] }
  zCodeQuota: { params: undefined; result: Quota[] }
  zCodeLogin: { params: { language: string; timezone: string }; result: { url: string } }
  zCodeRemove: { params: { email: string }; result: Done }
  zCodeRemoveAll: { params: undefined; result: Done }
  zCodeCheckAll: { params: undefined; result: Done }
  agentRouterAccounts: { params: undefined; result: Account[] }
  agentRouterAdd: { params: { keys: string[] }; result: Done }
  agentRouterRemove: { params: { email: string }; result: Done }
  agentRouterRemoveAll: { params: undefined; result: Done }
  agentRouterCheckAll: { params: undefined; result: Done }
  coArenaAccounts: { params: undefined; result: Account[] }
  coArenaQuota: { params: undefined; result: CoArenaQuota }
  coArenaDirectChecks: { params: undefined; result: boolean }
  setCoArenaDirectChecks: { params: { enabled: boolean }; result: Done }
  coArenaExperimentalContext: { params: undefined; result: boolean }
  setCoArenaExperimentalContext: { params: { enabled: boolean }; result: Done }
  claudeChatFreeLimit: { params: undefined; result: boolean }
  setClaudeChatFreeLimit: { params: { enabled: boolean }; result: Done }
  coArenaAdd: { params: { keys: string[] }; result: Done }
  coArenaRemove: { params: { email: string }; result: Done }
  coArenaRemoveAll: { params: undefined; result: Done }
  coArenaCheckAll: { params: undefined; result: Done }
  claudenAccounts: { params: undefined; result: Account[] }
  claudenAdd: { params: { keys: string[] }; result: Done }
  claudenRemove: { params: { email: string }; result: Done }
  claudenRemoveAll: { params: undefined; result: Done }
  claudenCheckAll: { params: undefined; result: Done }
  geminiAccounts: { params: undefined; result: Account[] }
  geminiAdd: { params: { keys: string[] }; result: Done }
  geminiRemove: { params: { email: string }; result: Done }
  geminiRemoveAll: { params: undefined; result: Done }
  geminiCheckAll: { params: undefined; result: Done }
  nvidiaBuildAccounts: { params: undefined; result: Account[] }
  nvidiaBuildAdd: { params: { keys: string[] }; result: Done }
  nvidiaBuildRemove: { params: { email: string }; result: Done }
  nvidiaBuildRemoveAll: { params: undefined; result: Done }
  nvidiaBuildCheckAll: { params: undefined; result: Done }
  sessionList: { params: { directory: string }; result: Session[] }
  sessionRecent: { params: { limit: number }; result: Session[] }
  /**
   * An empty `directory` makes a session without a project; a temporary one ends with the connection that made it.
   * `tools` limits the session to these tools or groups (`["browser"]`); `chrome` is the NabuCode extension's id of the Chrome it works in.
   */
  sessionCreate: { params: { directory?: string; temporary?: boolean; tools?: string[]; chrome?: string }; result: Session }
  sessionGet: { params: { sessionID: string }; result: Session }
  sessionStatuses: { params: { directory: string }; result: Record<string, SessionStatus> }
  sessionMessages: { params: { sessionID: string }; result: MessageWithParts[] }
  /** The newest messages before the cursor, extending the limit to include the first full turn. Unknown cursors fail. */
  sessionPage: { params: { sessionID: string; before?: string; limit: number }; result: MessagePage }
  /** Starts a turn, or queues the prompt while the session answers. */
  sessionPrompt: { params: Prompt; result: Done }
  /** Prompts waiting for the running turn, oldest first. */
  sessionQueue: { params: { sessionID: string }; result: Prompt[] }
  sessionAccepted: { params: { sessionID: string; messageID: string }; result: boolean }
  sessionDequeue: { params: { sessionID: string; messageID: string }; result: Done }
  /** The files a rollback to the person's message would restore. */
  sessionRollbackFiles: { params: { sessionID: string; messageID: string }; result: RolledFile[] }
  /** Takes the person's message and all after it out of the chat, with `files` also the agent's file changes; answers with the message. */
  sessionRollback: { params: { sessionID: string; messageID: string; files: boolean }; result: MessageWithParts }
  /** Brings back what rollbacks took since the last message; answers with the files changed since, which stay as they are. */
  sessionRestore: { params: { sessionID: string }; result: string[] }
  setCompaction: { params: CompactionSettings; result: Done }
  sessionCompact: { params: { sessionID: string; model: ModelRef; focus?: string }; result: Done }
  skills: { params: { directory: string }; result: SkillInfo[] }
  skillSources: { params: undefined; result: SkillSource[] }
  setSkillSources: { params: { sources: SkillSource[] }; result: Done }
  /** Where the notes of earlier sessions are kept, in the order the model sees them; for new chats and after a compaction. */
  setMemorySources: { params: { sources: SkillSource[] }; result: Done }
  setDisabledSkills: { params: { paths: string[] }; result: Done }
  commands: { params: undefined; result: CommandInfo[] }
  sessionAbort: { params: { sessionID: string }; result: Done }
  /** The queued prompt goes to the model now: a reply being written is cut off, running tools wrap up. The rest keeps waiting. */
  sessionInterrupt: { params: { sessionID: string; messageID: string }; result: Done }
  sessionRename: { params: { sessionID: string; title: string }; result: Done }
  sessionArchive: { params: { sessionID: string }; result: Done }
  /** Brings an archived session back to the lists. */
  sessionUnarchive: { params: { sessionID: string }; result: Done }
  sessionDelete: { params: { sessionID: string }; result: Done }
  questionList: { params: { directory: string }; result: QuestionRequest[] }
  /** The labels picked or the text typed, for each question in order. */
  questionReply: { params: { requestID: string; answers: string[][] }; result: Done }
  /** The user closed the questions without answering: the turn stops. */
  questionReject: { params: { requestID: string }; result: Done }
  /** The first is the default. */
  terminalShells: { params: undefined; result: Shell[] }
  /** Output and input then go through `NabuClient.terminalUrl`. */
  terminalCreate: {
    params: { directory: string; shell?: string; highlight: boolean; cols: number; rows: number }
    result: TerminalInfo
  }
  /** Live terminals of a project folder, oldest first. */
  terminalList: { params: { directory: string }; result: TerminalInfo[] }
  terminalResize: { params: { id: string; cols: number; rows: number }; result: Done }
  terminalClose: { params: { id: string }; result: Done }
  /** Tabs of the session's chat; frames and input go through the `/browser?id=` socket. */
  browserTabs: { params: { sessionID: string }; result: BrowserTab[] }
  /** An empty `url` opens an empty tab. */
  browserOpen: { params: { sessionID: string; url: string }; result: BrowserTab }
  browserGo: { params: { id: string; url: string; search?: string }; result: Done }
  browserClear: { params: { sites: boolean }; result: Done }
  browserStored: { params: undefined; result: BrowserStored }
  chromeExtension: { params: undefined; result: ChromeExtension }
  browserHistory: { params: { id: string; step: -1 | 1 }; result: Done }
  browserReload: { params: { id: string }; result: Done }
  browserClose: { params: { id: string }; result: Done }
  projectList: { params: undefined; result: Project[] }
  projectAdd: { params: { path: string; name: string }; result: Project[] }
  projectRename: { params: { path: string; name: string }; result: Project[] }
  projectRemove: { params: { path: string }; result: Project[] }
  projectReorder: { params: { paths: string[] }; result: Project[] }
  gitBranches: { params: { directory: string }; result: string[] }
  gitSwitch: { params: { directory: string; branch: string }; result: Done }
  fileList: { params: { directory: string; path: string }; result: FileEntry[] }
  gitChanges: { params: { directory: string }; result: GitChange[] }
  gitDiff: { params: { directory: string; path: string }; result: string }
  filesWatch: { params: { directory: string }; result: Done }
}

export type NabuEvent =
  | { type: "deepAiAccounts"; accounts: Account[] }
  | { type: "deepAiCredits"; credits: Credits | null }
  | { type: "deepAiLoginFailed"; message: string }
  | { type: "workBuddyAccounts"; accounts: Account[] }
  | { type: "workBuddyCredits"; credits: Credits | null }
  | { type: "workBuddyLoginFailed"; message: string }
  | { type: "connected" }
  | { type: "providersChanged" }
  | { type: "providerUpdated"; provider: string }
  | { type: "providerLoginFailed"; provider: string; message: string }
  | { type: "providerVerification"; provider: string; email: string; qr: string; error?: string }
  | { type: "agentRouterAccounts"; accounts: Account[] }
  | { type: "coArenaAccounts"; accounts: Account[] }
  | { type: "claudenAccounts"; accounts: Account[] }
  | { type: "geminiAccounts"; accounts: Account[] }
  | { type: "nvidiaBuildAccounts"; accounts: Account[] }
  | { type: "coArenaQuota"; quota: CoArenaQuota }
  | { type: "antigravityAccounts"; accounts: Account[] }
  | { type: "antigravityLoginFailed"; message: string }
  | { type: "antigravityQuota"; quota: Quota[] }
  | { type: "claudeAccounts"; accounts: Account[] }
  | { type: "claudeQuota"; quota: Quota[] }
  | { type: "chatGptAccounts"; accounts: Account[] }
  | { type: "chatGptQuota"; quota: Quota[] }
  | { type: "chatGptLoginFailed"; message: string }
  | { type: "grokAccounts"; accounts: Account[] }
  | { type: "grokQuota"; quota: Quota[] }
  | { type: "grokLoginFailed"; message: string }
  | { type: "zCodeAccounts"; accounts: Account[] }
  | { type: "zCodeQuota"; quota: Quota[] }
  | { type: "zCodeLoginFailed"; message: string }
  | { type: "sessionUpdated"; session: Session }
  | { type: "sessionDeleted"; session: Session }
  | { type: "sessionStatus"; directory: string; sessionID: string; status: SessionStatus }
  | { type: "messageUpdated"; directory: string; message: Message }
  /** Messages left the session or came back to it: read them again. */
  | { type: "sessionHistory"; directory: string; sessionID: string }
  /** The session's queued prompts after one was added, removed or delivered. */
  | { type: "sessionWarning"; sessionID: string; message: string }
  | { type: "queueUpdated"; directory: string; sessionID: string; queue: Prompt[] }
  | { type: "partUpdated"; directory: string; part: Part }
  | { type: "partDelta"; directory: string; messageID: string; partID: string; field: "text"; delta: string }
  | { type: "questionAsked"; directory: string; request: QuestionRequest }
  /** Answered, dismissed, or gone with its turn. */
  | { type: "questionClosed"; directory: string; sessionID: string; requestID: string }
  | { type: "terminalExited"; id: string }
  | { type: "terminalCreated"; directory: string; terminal: TerminalInfo }
  | { type: "browserTabsChanged"; sessionID: string; tabs: BrowserTab[] }
  | { type: "projectsChanged"; projects: Project[] }
  | { type: "filesChanged"; directory: string }

/** Events about one session's contents; they carry the directory the session lives in. */
export type SessionEvent = Extract<
  NabuEvent,
  {
    type:
      | "sessionUpdated"
      | "sessionDeleted"
      | "sessionStatus"
      | "messageUpdated"
      | "sessionHistory"
      | "queueUpdated"
      | "partUpdated"
      | "partDelta"
      | "questionAsked"
      | "questionClosed"
  }
>
