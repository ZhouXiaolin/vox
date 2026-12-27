export type JsonValue = null | boolean | number | string | JsonValue[] | JsonObject;

export interface JsonObject {
  [key: string]: JsonValue | undefined;
}

export type HostId = string;
export type HostIdInput = HostId | number;
export type ActionOrigin = "palette" | "invoke" | "rex do";
export type LogLevel = "info" | "warn" | "error";
export type LogValue = string | number | boolean | null | undefined;

export interface PluginSetupContext {
  readonly id: string;
  readonly dir: string;
}

export interface PluginModule<Options = JsonObject> {
  setup(options: Options, context: PluginSetupContext): void;
}

export interface ActionContext {
  readonly sessionId?: HostId | null;
  readonly windowId?: HostId | null;
  readonly blockId?: HostId | null;
  readonly clientId?: HostId | null;
  readonly origin?: ActionOrigin;
  readonly cwd?: string | null;
}

export interface ActionSpec<Args extends object = JsonObject, Result = JsonValue | void> {
  name: string;
  title?: string;
  description?: string;
  category?: string;
  keywords?: string;
  args?: Readonly<Record<string, string>>;
  run(context: ActionContext, args: Args): Result;
}

export type BindHandler<Args extends object = JsonObject, Result = JsonValue | void> = (context: ActionContext, args: Args) => Result;

export interface CancelHandle {
  cancel(): void;
}

export interface EnvironmentVariables {
  readonly [name: string]: string | undefined;
}

export interface FsApi {
  read(path: string): string | undefined;
  write(path: string, text: string): true;
  append(path: string, text: string): true;
  mkdir(path: string): true;
  remove(path: string): true;
  rename(from: string, to: string): true;
  list(path: string): string[];
  exists(path: string): boolean;
  isDir(path: string): boolean;
  mtime(path: string): number | undefined;
}

export interface JsonApi {
  encode(value: JsonValue | undefined): string;
  decode<Value = JsonValue>(text: string): Value;
}

export type PickValue = string | number | boolean;

export interface PickChoice<Value extends PickValue = PickValue> {
  id: Value;
  title?: string;
  subtitle?: string;
  description?: string;
}

export type PickItem = string | PickChoice;

export interface PickOptions<Items extends readonly PickItem[], Multiple extends boolean = false, Other extends boolean = false> {
  title?: string;
  placeholder?: string;
  items: Items;
  value?: string;
  multiple?: Multiple;
  allowOther?: Other;
}

export interface PickOther {
  text: string;
}

export type PickItemValue<Item extends PickItem> = Item extends string ? Item : Item extends PickChoice<infer Value> ? Value : never;

export type PickResult<Items extends readonly PickItem[], Multiple extends boolean, Other extends boolean> = Multiple extends true
  ? PickItemValue<Items[number]>[] | (Other extends true ? PickOther : never)
  : PickItemValue<Items[number]> | (Other extends true ? PickOther : never);

export interface InputOptions {
  title?: string;
  prompt?: string;
  placeholder?: string;
  value?: string;
  default?: string;
}

export interface UiApi {
  pick<Items extends readonly PickItem[], Multiple extends boolean = false, Other extends boolean = false>(
    options: PickOptions<Items, Multiple, Other>,
  ): PickResult<Items, Multiple, Other> | undefined;
  input(options?: InputOptions): string | undefined;
}

export interface LayoutExitOptions {
  onCompletion?: boolean;
}

export interface TerminalLayoutOptions {
  cwd?: string | null;
  command?: string | readonly string[];
  exit?: LayoutExitOptions;
  initialInput?: string;
}

export interface LayoutBlock {
  type?: "block";
  label?: string;
  flavor?: string;
  options?: TerminalLayoutOptions;
  block?: LayoutBlock;
}

export type Layout = LayoutBlock;

export type SplitDirection = "horizontal" | "vertical";
export type SplitSide = "before" | "after";
export type LayerState = "normal" | "minimized";
export type BlockPlacement = "placed" | "detached";

export type BoundsInput = readonly [number, number, number, number] | Readonly<{ x: number; y: number; width: number; height: number }>;
export type Bounds = [number, number, number, number];

export interface SessionSummary {
  sessionId: HostId;
  label: string;
  windowIds: HostId[];
  activeWindowId: HostId | null;
}

export interface SessionListResult {
  sessions: SessionSummary[];
}

export interface BlockInfo {
  blockId: HostId;
  windowId: HostId | null;
  layerId: HostId | null;
  sessionId: HostId;
  label: string | null;
  title: string;
  focused: boolean;
  placed: boolean;
  creatorName: "com.superlogical.terminal";
  placement: BlockPlacement;
  owner: null;
}

export interface LayerInfo {
  layerId: HostId;
  kind: "tiled" | "floating";
  blocks: BlockInfo[];
  state?: LayerState;
  bounds?: Bounds;
}

export interface WindowInfo {
  windowId: HostId;
  label: string | null;
  focusedBlockId: HostId | null;
  layers: LayerInfo[];
}

export interface SessionViewResult {
  sessionId: HostId;
  label: string;
  activeWindowId: HostId | null;
  windowId: HostId | null;
  windows: WindowInfo[];
}

export interface SessionViewParams {
  sessionId?: HostIdInput | null;
  blockId?: HostIdInput | null;
}

export interface SessionInitialWindow {
  windowLabel?: string | null;
  layout?: Layout;
}

export interface SessionCreateParams {
  label?: string | null;
  initialWindows?: readonly SessionInitialWindow[];
}

export interface SessionCreateResult {
  sessionId: HostId;
  windowId: HostId;
  windowIds: HostId[];
  blockIds: HostId[];
}

export interface SessionNewWindowParams {
  sessionId?: HostIdInput | null;
  windowLabel?: string | null;
  focus?: boolean;
  layout: Layout;
}

export interface SessionNewWindowResult {
  windowId: HostId;
  blockIds: HostId[];
}

export interface SessionNewSplitParams {
  sessionId?: HostIdInput | null;
  anchorId?: HostIdInput | null;
  direction: SplitDirection;
  side: SplitSide;
  focus?: boolean;
  ratio?: number;
  layout: Layout;
}

export interface SessionBlockIdsResult {
  blockIds: HostId[];
}

export interface SessionIdParams {
  sessionId?: HostIdInput | null;
}

export interface SessionWindowParams extends SessionIdParams {
  windowId: HostIdInput;
}

export interface SessionBlockParams extends SessionIdParams {
  blockId: HostIdInput;
}

export interface SessionSetBlockLabelParams extends SessionBlockParams {
  label: string | null;
}

export interface SessionSelectParams extends SessionIdParams {
  windowId?: HostIdInput | null;
}

export interface SessionDescribeBlockParams {
  blockId: HostIdInput;
}

export interface SessionListBlocksParams {
  sessionId?: HostIdInput | null;
}

export interface SessionListBlocksResult {
  blocks: BlockInfo[];
}

export interface SessionDescribeBlockResult {
  block: BlockInfo;
}

export interface SessionNewLayerParams {
  sessionId?: HostIdInput | null;
  anchorId?: HostIdInput | null;
  windowId?: HostIdInput | null;
  bounds?: BoundsInput | null;
  focus?: boolean;
  layout: Layout;
}

export interface SessionLayerIdsResult {
  layerId: HostId;
  blockIds: HostId[];
}

export interface SessionFloatBlockParams {
  blockId: HostIdInput;
  bounds?: BoundsInput | null;
}

export interface SessionSetLayerStateParams {
  layerId: HostIdInput;
  state: LayerState;
}

export interface SessionCloseLayerParams {
  layerId: HostIdInput;
}

export interface SessionMoveBlockBase {
  sessionId?: HostIdInput | null;
  blockId: HostIdInput;
  direction: SplitDirection;
  side: SplitSide;
}

export type SessionMoveBlockParams = SessionMoveBlockBase & (
  | { anchorBlockId: HostIdInput; anchorId?: never }
  | { anchorId: HostIdInput; anchorBlockId?: never }
);

export interface SessionNewBlockParams extends Layout {
  sessionId?: HostIdInput | null;
  scope?: HostIdInput | null;
}

export interface SessionBlockResult {
  blockId: HostId;
}

export interface EmptyResult {}

export interface SessionApi {
  list(): SessionListResult;
  view(params?: SessionViewParams): SessionViewResult;
  create(params: SessionCreateParams): SessionCreateResult;
  newWindow(params: SessionNewWindowParams): SessionNewWindowResult;
  newSplit(params: SessionNewSplitParams): SessionBlockIdsResult;
  closeWindow(params: SessionWindowParams): EmptyResult;
  focusBlock(params: SessionBlockParams): EmptyResult;
  setBlockLabel(params: SessionSetBlockLabelParams): EmptyResult;
  select(params: SessionSelectParams): EmptyResult;
  listBlocks(params?: SessionListBlocksParams): SessionListBlocksResult;
  describeBlock(params: SessionDescribeBlockParams): SessionDescribeBlockResult;
  newLayer(params: SessionNewLayerParams): SessionLayerIdsResult;
  floatBlock(params: SessionFloatBlockParams): SessionLayerIdsResult;
  setLayerState(params: SessionSetLayerStateParams): EmptyResult;
  closeLayer(params: SessionCloseLayerParams): EmptyResult;
  moveBlock(params: SessionMoveBlockParams): EmptyResult;
  newBlock(params: SessionNewBlockParams): SessionBlockResult;
  detachBlock(params: SessionBlockParams): EmptyResult;
  attach(): EmptyResult;
  detach(): EmptyResult;
}

export interface ForegroundInfo {
  cwd: string;
  command: string;
  name: string;
  pid: number | null;
}

export interface ProgramStatusRecord {
  app: "claude-code" | "codex" | null;
  effectiveApp: "claude-code" | "codex" | null;
  state: "idle" | "working" | "blocked" | "error" | "done";
  msg: string | null;
}

export interface DirEntryInfo {
  name: string;
  file: boolean;
  size: number;
}

export interface ListDirOkResult {
  status: "ok";
  path: string;
  entries: DirEntryInfo[];
  truncated: boolean;
}

export interface ListDirNotFoundResult {
  status: "not_found";
  path: string;
}

export type ListDirResult = ListDirOkResult | ListDirNotFoundResult;

export type BlockCreator = "com.superlogical.terminal";

export interface BlockCallBaseParams {
  blockId?: HostIdInput | null;
  sessionId?: HostIdInput | null;
}

export interface BlockCallDataMap {
  process: { params: BlockCallBaseParams; result: { foreground: ForegroundInfo } };
  pwd: { params: BlockCallBaseParams; result: { path: string; pwd: string } };
  title: { params: BlockCallBaseParams; result: { title: string } };
  programStatus: { params: BlockCallBaseParams; result: { records: ProgramStatusRecord[] } };
  listDir: {
    params: BlockCallBaseParams & { path?: string; files?: boolean; limit?: number };
    result: ListDirResult;
  };
  downloadBegin: {
    params: BlockCallBaseParams & { path: string };
    result: { path: string; name: string; size: number };
  };
}

export type BlockMethod = keyof BlockCallDataMap;
export type BlockCallParams<Method extends BlockMethod> = BlockCallDataMap[Method]["params"];
export type BlockCallResult<Method extends BlockMethod> = BlockCallDataMap[Method]["result"];

type RequiredKeys<Value> = {
  [Key in keyof Value]-?: {} extends Pick<Value, Key> ? never : Key;
}[keyof Value];

type BlockCallArguments<Method extends BlockMethod> = [RequiredKeys<BlockCallParams<Method>>] extends [never]
  ? [args?: BlockCallParams<Method>]
  : [args: BlockCallParams<Method>];

export type BlockMethodCallParams<Method extends BlockMethod> = {
  [Current in Method]: Omit<BlockCallParams<Current>, "blockId"> & { blockId: HostIdInput; method: Current };
}[Method];

export interface BlockApi {
  call<Method extends BlockMethod>(creator: BlockCreator, method: Method, ...args: BlockCallArguments<Method>): BlockCallResult<Method>;
}

export interface ClientInfo {
  clientId: HostId;
  info: {
    kind: "app";
    name: "Nex";
  };
}

export interface ClientListResult {
  clients: ClientInfo[];
}

export interface ClientPerformParams {
  action: "session.select";
  args: SessionSelectParams;
}

export interface ClientApi {
  list(): ClientListResult;
  perform(params: ClientPerformParams): EmptyResult;
  queue(name: "session.select", args?: SessionSelectParams): void;
}

export interface ExecOptions {
  cwd?: string;
  env?: Readonly<Record<string, string | number | boolean | null | undefined>>;
  stdin?: string;
  timeout?: number;
}

export interface ExecStartOptions extends ExecOptions {
  detach?: boolean;
}

export interface ExecResult {
  ok: boolean;
  code: number | null;
  stdout: string;
  stderr: string;
  timedOut: boolean;
}

export interface ExecHandle {
  wait(): ExecResult;
}

export interface ExecApi {
  (argv: string | readonly string[], options?: ExecOptions): ExecResult;
  start(argv: string | readonly string[], options?: ExecStartOptions): ExecHandle;
}

export interface SessionCreatedEvent {
  readonly context: { readonly sessionId: HostId };
  readonly data: { readonly sessionId: HostId };
}

export interface ClientChangedEvent {
  readonly context: { readonly sessionId: HostId | null };
  readonly data: { readonly clientId: "nex"; readonly sessionId: HostId | null; readonly windowId: HostId | null };
}

export interface TerminalTitleChangedEvent {
  readonly context: { readonly sessionId: HostId | null; readonly windowId: HostId | null; readonly blockId: HostId };
  readonly data: { readonly title: string; readonly owner: { readonly pid: number | null } };
}

export interface TerminalPwdChangedEvent {
  readonly context: { readonly sessionId: HostId | null; readonly windowId: HostId | null; readonly blockId: HostId };
  readonly data: { readonly pwd: string; readonly owner: { readonly pid: number | null } };
}

export interface TerminalProcessChangedEvent {
  readonly context: { readonly sessionId: HostId | null; readonly windowId: HostId | null; readonly blockId: HostId };
  readonly data: { readonly foreground: ForegroundInfo };
}

export interface NexEventMap {
  terminalProcessChanged: TerminalProcessChangedEvent;
  "terminal.processChanged": TerminalProcessChangedEvent;
  terminalTitleChanged: TerminalTitleChangedEvent;
  "terminal.titleChanged": TerminalTitleChangedEvent;
  terminalPwdChanged: TerminalPwdChangedEvent;
  "terminal.pwdChanged": TerminalPwdChangedEvent;
  sessionCreated: SessionCreatedEvent;
  clientChanged: ClientChangedEvent;
}

export type NexEventName = keyof NexEventMap;
export type NexEventHandler<Event extends NexEventName> = (
  context: NexEventMap[Event]["context"],
  data: NexEventMap[Event]["data"],
) => void;
export type NexEventData<Event extends NexEventName> = NexEventMap[Event]["data"];
export type NexWaitFilter<Event extends NexEventName> = {
  [Key in keyof (NexEventMap[Event]["context"] & NexEventMap[Event]["data"])]?: (
    NexEventMap[Event]["context"] & NexEventMap[Event]["data"]
  )[Key] extends string | number | boolean | null | undefined
    ? (NexEventMap[Event]["context"] & NexEventMap[Event]["data"])[Key]
    : never;
};

export interface NexOtherCallMap {
  "block.close": { params: SessionBlockParams; result: EmptyResult };
  "client.list": { params: undefined; result: ClientListResult };
  "client.perform": { params: ClientPerformParams; result: EmptyResult };
}

export type NexSessionCallMethod = `session.${keyof SessionApi & string}`;
export type NexCallMethod = NexSessionCallMethod | "block.method" | keyof NexOtherCallMap;

type CallArguments<Params> = [Params] extends [undefined]
  ? []
  : undefined extends Params
    ? [params?: Exclude<Params, undefined>]
    : [params: Params];

export interface LayoutApi {
  block(options?: LayoutBlock): LayoutBlock & { type: "block" };
}

export type ScriptArgs = Readonly<Record<string, string | number | boolean>>;

export interface TimerHandle {
  cancel(): void;
}

export interface NexBaseApi {
  readonly version: "1.0.1";
  readonly app: "nex";
  readonly fs: FsApi;
  readonly json: JsonApi;
  readonly ui: UiApi;
  readonly session: SessionApi;
  readonly layout: LayoutApi;
  readonly block: BlockApi;
  readonly client: ClientApi;
  readonly exec: ExecApi;
  log(level: LogLevel, message?: LogValue): void;
  stop(code?: number): never;
  invoke<Result = JsonValue | undefined>(name: string, args?: JsonObject): Result;
  call<Method extends keyof SessionApi>(method: `session.${Method & string}`, ...args: Parameters<SessionApi[Method]>): ReturnType<SessionApi[Method]>;
  call<Method extends BlockMethod>(method: "block.method", params: BlockMethodCallParams<Method>): BlockCallResult<Method>;
  call<Method extends keyof NexOtherCallMap>(
    method: Method,
    ...args: CallArguments<NexOtherCallMap[Method]["params"]>
  ): NexOtherCallMap[Method]["result"];
  on<Event extends NexEventName>(event: Event, handler: NexEventHandler<Event>): CancelHandle;
  servers(): [];
  server(label: string): never;
}

export interface NexPluginApi extends NexBaseApi {
  readonly args: JsonObject | undefined;
  readonly sessionId: HostId | null | undefined;
  readonly windowId: HostId | null | undefined;
  readonly blockId: HostId | null | undefined;
  readonly clientId: HostId | null | undefined;
  readonly origin: ActionOrigin | undefined;
  readonly cwd: string | null | undefined;
  action<Args extends object = JsonObject, Result = JsonValue | void>(spec: ActionSpec<Args, Result>): void;
  bind<Args extends object = JsonObject, Result = JsonValue | void>(key: string, target: BindHandler<Args, Result>): void;
  bind(key: string, target: string): void;
}

export interface NexScriptApi extends NexBaseApi {
  readonly args: ScriptArgs;
  readonly sessionId: undefined;
  readonly windowId: undefined;
  readonly blockId: HostId | null;
  readonly clientId: undefined;
  readonly origin: undefined;
  readonly cwd: undefined;
  after(seconds: number, callback: () => void): TimerHandle;
  every(seconds: number, callback: () => void): TimerHandle;
  sleep(seconds: number): void;
  wait<Event extends NexEventName>(event: Event, timeout: number): NexEventData<Event> | undefined;
  wait<Event extends NexEventName>(event: Event, filter?: NexWaitFilter<Event>, timeout?: number): NexEventData<Event> | undefined;
}

export type NexApi = NexPluginApi;
