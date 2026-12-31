# 桌面 Agent 的预览与验收

## 查看原生界面

在仓库根目录运行以下命令。脚本使用调试版 `shell_preview`，为每张图片创建临时配置、模拟凭据和独立聊天库。场景里的 Cloud API、终端输出和模型响应都是测试数据。

```sh
python3 scripts/preview_agent.py --matrix
```

打开 `target/agent-preview/index.html`，选择普通聊天、执行时间线、操作审批、文件 Diff、异常恢复、历史会话、@ 引用与分支、切换提供商或终端设置。深浅两种主题各有 300、356、400、480 和 720 px 五种面板宽度。压缩包 `target/agent-preview/agent-preview.zip` 只包含预览页和 90 张 PNG。

不带 `--matrix` 时只生成两种主题下的 400 px 图片。已经重新编译预览程序后可加 `--skip-build`。单独检查某个场景时可直接指定主题、字号和种子色。

```sh
MIAOMINAL_PREVIEW_LANGUAGE=en cargo run -p miaominal-ui --example shell_preview -- \
  target/agent-preview/english.png 356 740 light 14 '#749FFF' agent-approval
```

要查看同名模型在两个提供商之间切换的过程，可以让预览程序采集原生帧。以下命令在 PNG 旁生成同名 GIF，放慢播放以便检查标签过渡。

```sh
MIAOMINAL_PREVIEW_MOTION=1 cargo run -p miaominal-ui --example shell_preview -- \
  target/agent-preview/provider-switch.png 400 740 dark 14 '#749FFF' agent-provider
```

## 验证会话和执行记录

1. 在同一会话使用两个模型，重启应用。查看回复标题与详情，核对请求模型、响应 ID 和用量。早期未保存模型身份的记录显示「助手」。
2. 输入 `@` 选择主机，发送后在用户气泡和对话搜索中核对主机名。点输入框底部的终端图标可以预览本次附带的工作目录、选区和输出，也可以排除终端内容。编辑提问、重新生成和继续生成会保留原会话，在新会话标题后显示「· 分支」。从历史列表打开原会话。带主机引用的提问会先进入草稿，确认内容和目标后再发送。
3. 在隔离测试终端中检查同一条命令的复制、填入和运行。填入只接受单行，不提交回车。手动运行和恢复会再次核对原目标。手动结果与原回复关联，点「让 AI 分析结果」后可检查待发内容。
4. 审批期间提高命令风险，或将权限收紧到只读。检查重新审批或拒绝结果。长输出、非零退出、超时和执行结果未知应分别核对。
5. 修改受管文本文件前先在外部改变文件内容，检查写入被拒绝。成功修改后，再次改变文件内容并尝试恢复，检查恢复被拒绝。
6. 排队后停止当前回合，核对待发文字可以取回。重新打开历史时仅恢复待发文字，不自动发送。停止对话不等于停止后台进程。重新连接后须先在原目标查询任务状态，才能请求停止任务。

## 兼容性与限制

- 执行元数据保存在加密的聊天条目中。会话设置中的草稿、排队文字、分支关系和置顶状态保存在本地。提供商同步协议保持 v5。
- 文件备份覆盖符合条件的已有单个文本文件。新建文件、包含已识别敏感值的原文、批量补丁和任意 Shell 操作均无通用撤回保证。回读核对只证明文件内容一致，服务健康需要另行验证。
- 流式日志预览覆盖支持的 PTY 和 POSIX SSH 执行路径。其他通道可能仅返回最终结果。输出脱敏依赖已知凭据格式，图片中的敏感内容需要发送者自行检查。
- 草稿文字经过短暂防抖后写入。未发送附件和滚动位置仅在应用运行期间随会话保留。远端任务通过显式查询更新，重启后不会直接接管进程。
- 预览脚本校验图片格式与尺寸。`agent-provider` 会点击同一模型的第二个提供商，检查标签的动效和复位，再展开菜单截图。需结合实际字体、语言和缩放比例抽查文字换行和交互。千轮搜索、长文和大型 Diff 的用例验证数据处理，不衡量桌面端帧率。

## 自动检查

```sh
cargo check --workspace
cargo test -p miaominal-agent -p miaominal-services -p miaominal-storage \
  -p miaominal-ssh -p miaominal-ui -p miaominal-android --lib
cargo test -p miaominal-services --test sync_desktop --test forward_desktop
```
