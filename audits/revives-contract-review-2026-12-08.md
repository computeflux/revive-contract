# revives/ 合约审查报告

| 项目 | 内容 |
|---|---|
| 文档版本 | v2.8 |
| 审查日期 | 2026-12-08 |
| 复核日期 | 2026-12-08（逐条确认见附录 D；v2.6 修复 M-10；v2.7 修复全部 High/Medium；v2.8 修正 ABI 名称并支持 `name` 别名） |
| 审查基线 | `main` @ `b286764`（Remove worker, asset, and region storage from Subnet contract） |
| 审查范围 | `revives/Proxy`、`revives/Subnet`、`revives/Token`，以及 `primitives` |
| 对照基准 | `evms/contracts/Token.sol`（Solidity 原实现）、`README.md`、`docs/token-erc20-design.md` |
| 工具链 | `rust-toolchain.toml` → `nightly-2026-02-01`；`cargo 1.95.0-nightly` |
| 审查方式 | 源码逐行审查 + 宏展开验证 + 单元测试执行 + 临时运行时探针（已还原） |
| 工作区状态 | M-01/C-01/C-02 修复：`Subnet`/`Token` 合约与测试修改；本文档新增总表 |

---

## 1. 总体结论

共 32 条：Critical 0 / High 3 / Medium 10 / Low 19。已关闭/设计如此：C-01、C-02、L-10、L-13（见第 3 节，不计入本表）。状态与跳转如下：

| ID | 级别 | 问题 | 状态 | 详情 |
|---|---|---|---|---|
| H-01 | High | Solidity ABI selector 不匹配，旧 ABI 静默 no-op | 已修复 | [查看](#h-01) |
| H-02 | High | `secret_deposit` 资金永久锁定，阻止注销 | 已修复 | [查看](#h-02) |
| H-03 | High | `secret_register` 无去重；id0 零门槛验证者 | 已修复 | [查看](#h-03) |
| M-01 | Medium | Subnet 单元测试 8/15 失败 | 已修复 | [查看](#m-01) |
| M-02 | Medium | `get_events` 无上界循环 | 已修复 | [查看](#m-02) |
| M-03 | Medium | fallback ABI `stateMutability` 宏错误 | 已修复（含宏） | [查看](#m-03) |
| M-04 | Medium | pending 提现协议费未结算；无紧急提取 | 已修复 | [查看](#m-04) |
| M-05 | Medium | `set_erc20_token` 允许 `rate=0`，提现除零 | 已修复 | [查看](#m-05) |
| M-06 | Medium | ERC20 返回值解析过严 | 已修复 | [查看](#m-06) |
| M-07 | Medium | `calc_new_validators` 权重残留 | 已修复 | [查看](#m-07) |
| M-08 | Medium | `claim_withdrawal_sol` 违反 CEI | 已修复 | [查看](#m-08) |
| M-09 | Medium | fallback 不校验 `points > 0` | 已修复 | [查看](#m-09) |
| M-10 | Medium | `secrets`/`code_versions`/`get_events` 无界 + 64KB 分配器 | 已修复 | [查看](#m-10) |
| L-01 | Low | 已注销节点仍出现在 `boot_nodes`/`secrets` | 待修复 | [Low 表](#low) |
| L-02 | Low | Proxy `upgrade`/`transfer_admin` 允许零地址 | 待修复 | [Low 表](#low) |
| L-03 | Low | `get_erc20_list_sol` 返回结构与 Solidity 不兼容 | 待修复 | [Low 表](#low) |
| L-04 | Low | 无 EVM log，仅有 EventRecord | 待修复 | [Low 表](#low) |
| L-05 | Low | 缺少 `toValue` 等 sol 视图 | 待修复 | [Low 表](#low) |
| L-06 | Low | `secret_delete` 可重复；`secret_update` 不检查 `terminal_block` | 待修复 | [Low 表](#low) |
| L-07 | Low | `epoch + 1` u32 溢出（理论） | 待修复 | [Low 表](#low) |
| L-08 | Low | README 与 Subnet 实现不一致 | 待修复 | [Low 表](#low) |
| L-09 | Low | `secret_deposit` 测试空断言 | 待修复 | [Low 表](#low) |
| L-11 | Low | 零地址 owner/admin | 待修复 | [Low 表](#low) |
| L-12 | Low | fee-on-transfer ERC20 记账偏差 | 待修复 | [Low 表](#low) |
| L-14 | Low | `secret_deposit` 无事件 | 待修复 | [Low 表](#low) |
| L-15 | Low | `fallback` 与 `recharge_impl` 手续费行为不一致 | 待修复 | [Low 表](#low) |
| L-16 | Low | `EpochInfo.now` 时间戳 vs 区块高度 | 待修复 | [Low 表](#low) |
| L-17 | Low | 入口 calldata 1024 字节截断 | 待修复 | [Low 表](#low) |
| L-18 | Low | pending 提现无事件 | 待修复 | [Low 表](#low) |
| L-19 | Low | `validator_join` 可复活已注销节点 | 待修复 | [Low 表](#low) |
| L-20 | Low | `code_version_len` 语义为 next id | 待修复 | [Low 表](#low) |
| L-21 | Low | sol `Err` revert data 为空 | 待修复 | [Low 表](#low) |

> L-01~L-21 中，L-10、L-13 已关闭（设计如此），其余详情统一跳转到第 6 节 Low 表。

> **修复状态（2026-12-08）**：H-01~H-03、M-01~M-10 已修复；C-01、C-02、L-10、L-13 已关闭（设计如此，见第 3 节）；Subnet 22/22、Token 68/68；仅 Low 待处理。

> **本轮修复要点**：
> - H-01：所有 `sol` 函数加显式 Solidity selector，并通过 `name` 别名让生成的 ABI 名称也匹配（`recharge`/`rechargeErc20`/`owner`…）。
> - H-02：新增 `secret_unmortgage` / `secret_mortgage`；`secret_deposit` 加 `payable` 并拒绝已注销节点。
> - H-03：owner→node 唯一映射；移除 id0 自动验证者，需 gov `validator_join`。
> - M-02：由 M-10 的 `get_events(..., limit)` 覆盖。
> - M-03：修复宏 fallback ABI（`payable`），`target/token.sol.abi.json` 已验证。
> - M-04：pending 手续费记录并在 claim 结算；新增 `emergency_withdraw` / `emergency_withdraw_erc20`。
> - M-05：`set_erc20_token` 校验 `rate > 0`。
> - M-06：ERC20 无返回值视为成功。
> - M-07：epoch 切换清理被移除节点权重。
> - M-08：claim 先置 DONE 再转账。
> - M-09：fallback 在 `points == 0` 时 revert。

**核心结论：**

1. **Token 的“Sol ABI”函数无法按 Solidity 原 ABI 调用**。宏按 Rust 标识符（`recharge_sol`、`owner_sol`…）计算 selector，与 `Token.sol` 的 `recharge()`、`owner()` 等全部不一致；未匹配的调用会静默落入 fallback 并返回空成功。（若前端使用本仓库宏生成的 ABI，则可正常调用；问题在于不能按旧 Solidity ABI 平滑替换。）
2. **`secret_deposit` 是一个只进不出的接口**：合约内没有任何提取/罚没抵押的路径，而 `secret_delete` 又要求抵押为 0，导致节点无法注销、资金永久锁定。
3. **Subnet 单元测试 8/15 失败**（`InvalidBlsKey`），当前不具备有效回归能力。
4. **fallback 的 ABI `stateMutability` 由宏错误生成**：`strip_revive_attrs` 先清空属性，导致所有 fallback 恒为 `nonpayable`；Token 的 `payable` 也未生效。直接转账充值会被标准 EVM 工具拒绝。

> **复核状态**：以上结论已于 2026-12-08 逐条复核。行为类结论用临时探针测试验证；纯静态项用宏展开 / 代码 / grep 验证。逐条结果见第 11 节「附录 D」。第二次复核（v1.2）补充了 M-10 与 L-10~L-16；第三次复核（v1.3）修正了 M-03（宏层 fallback ABI 缺陷），并补充 L-17~L-21；第四次复核（v1.4）用 `target/token.sol.abi.json` 与临时探针实证了 M-03、L-03、L-17~L-21。临时探针已全部还原；M-01/C-01 的修复见对应条目。

---

## 2. 审查范围与方法

### 2.1 文件清单

| 文件 | 行数 | 说明 |
|---|---|---|
| `revives/Token/src/contract.rs` | 899 | 积分充值/提现、ERC20、relay 事件 |
| `revives/Token/src/errors.rs` | 31 | 错误类型 |
| `revives/Token/src/tests.rs` | 759 | 单元测试（60 个） |
| `revives/Subnet/src/contract.rs` | 681 | Secret 节点、验证者、epoch、代码版本 |
| `revives/Subnet/src/datas.rs` | 36 | `SecretNode`/`EpochInfo`/`CodeVersion` |
| `revives/Subnet/src/errors.rs` | 30 | 错误类型 |
| `revives/Subnet/src/tests.rs` | 274 | 单元测试（15 个） |
| `revives/Proxy/src/contract.rs` | 105 | 透明代理、delegate_call、升级 |
| `primitives/src/{lib,types}.rs` | 81 | `ensure!` 宏、共享类型 |

### 2.2 验证命令

```bash
cargo test -p token --offline      # 60 passed, 0 failed
cargo test -p subnet --offline     # 7 passed, 8 failed
cargo wrevive build -p token       # 构建通过；ABI 生成因 HOST 环境变量缺失未输出
cargo expand -p token --lib        # 用于确认实际 dispatch selector
```

### 2.3 关键框架语义确认

审查过程中核对了 `wrevive` 框架的以下实现，避免误报：

| 语义 | 结论 | 依据 |
|---|---|---|
| `return_value` 是否终止执行 | 是（返回类型为 `!`） | `wrevive-api/src/env.rs` |
| `env().transfer` 是否执行接收方代码 | 实现为 `call`（空 data + value），会执行；但 `CallFlags::empty()` 禁止重入 | `wrevive-api/src/on_chain.rs` |
| `U256` 溢出行为 | `ruint` 的 `Add/Mul`，溢出 panic/abort（即 revert），不会静默回绕 | `pvm-contract-sdk` 重导出 `ruint` |
| `payable` 是否运行时校验 | 否，仅影响 ABI 的 `stateMutability` | 宏仅 `abi.rs` 使用；`codegen.rs` 无 value 检查 |
| `List::clear` 是否回退 `len` | 否，id 单调递增，不会复用 | `wrevive-api/src/list.rs` |
| 未匹配 selector 的行为 | 调用 `fallback`；无 fallback 则 revert | 宏展开代码 |

---

## 3. 已关闭（不计入 bug 列表）

> C-01、C-02、L-10、L-13 已按架构/设计关闭，保留记录供追溯，不计入上方总表。

<a id="c-01"></a>
### C-01 初始化可被抢跑（架构上不成立，已关闭）

**位置**
- `revives/Subnet/src/contract.rs:73-86`（`init`）
- `revives/Token/src/contract.rs:105-111`（`init`）

**描述**

两个 `init` 都是公开的、无调用者限制的 `message`：

```rust
// Subnet
if let Some(_) = GOV_CONTRACT.get() { return Ok(()); }
let caller = env().caller();
GOV_CONTRACT.set(&caller);            // 首个调用者 = 治理合约
```

```rust
// Token
if OWNER.get().is_some() { return Ok(()); }
let owner_addr = owner.unwrap_or(api.caller());
OWNER.set(&owner_addr);               // 首个调用者 = Owner
```

合约中**没有任何修改 `GOV_CONTRACT` / `OWNER` 的接口**。因此若部署脚本没有在同一笔交易/同一原子流程内完成 `deploy + init`，攻击者可抢跑成为治理方或 Owner。

**影响**

- `Subnet` 抢跑者成为 `gov` 后，可调用 `set_epoch_slot`、`set_boot_nodes`、`validator_join/delete`、`add/delete_code_version`，控制验证者集合与 TEE 代码版本白名单。
- `Token` 抢跑者成为 `owner` 后，可修改 `rate`、`token_unit`、`subnet`、ERC20 注册表。结合 `SUBNET` 权限，可把 `subnet` 设为自身地址，再以任意 `rate` 调用 `withdraw` 抽走合约余额（`withdraw_impl` 仅校验 `balance >= native_amount`）。

**建议**

1. 保持 `init()` 轻量；由部署流程保证侧链在部署时立即调用。
2. 当前架构治理方是整条链，无需 `transfer_gov`；Token 保留 `transfer_owner` 作为 owner 管理接口。
3. 部署脚本必须把 `deploy + init` 放在同一原子流程中。

**结论修正（2026-12-08）**：按实际部署模型，`init()` 由部署方（SUDO）在部署时调用；若 `init` 不成功，该合约即视为无效并重新部署，因此不存在“被抢跑后合约被接管”的问题，C-01 关闭。按要求不设调用者门禁，并移除 `transfer_gov`（治理权归侧链 `TEE_CHAIN_MULTI_KEY`，不转移）。Token 保留 `transfer_owner` 作为 owner 管理接口。

---

<a id="c-02"></a>
### C-02 `set_next_epoch` 首次调用者成为侧链多签（设计如此，已关闭）

**位置**：`revives/Subnet/src/contract.rs:523-554`（关键 `L531-536`）

**描述**

```rust
let key = TEE_CHAIN_MULTI_KEY.get().unwrap_or(Address::zero());
if key == Address::zero() {
    TEE_CHAIN_MULTI_KEY.set(&caller);   // 首个调用者即侧链多签
} else {
    ensure!(caller == key, Error::InvalidTeeChainCaller);
}
```

`set_next_epoch` 不是 `ensure_from_gov`，也没有在 `init` 中由治理方设置 `TEE_CHAIN_MULTI_KEY`。真实链上 `block_number` 远大于默认 `epoch_slot = 72000`，因此攻击者可在部署后立即调用：

1. 把自己写成 `TEE_CHAIN_MULTI_KEY`；
2. 同时通过 `EpochNotExpired` 校验；
3. 推进 `EPOCH` 并触发 `calc_new_validators()`。

此后真正的侧链多签将永久被拒绝（`InvalidTeeChainCaller`），且合约没有轮换 key 的接口。

**影响**：侧链多签身份被劫持；epoch 推进与验证者集合重算可被攻击者触发/阻断。

**结论修正（2026-12-08）**：`GOV_CONTRACT` 是 **SUDO** 账户（前期管理/应急，稳定后通过 `close_sudo()` 置零）；`TEE_CHAIN_MULTI_KEY` 是**真实管理员**，由首次成功的 `set_next_epoch` 捕获（侧链地址，恒定）。`ensure_from_gov` 同时接受 SUDO 与 TEE。因此“首次调用者成为侧链多签”是设计行为，不是漏洞；C-02 关闭。

**实现（2026-12-08）**：`init` 记录 SUDO（`GOV_CONTRACT`）、`TEE_CHAIN_MULTI_KEY` 置零；`set_next_epoch` 恢复首次成功捕获；`ensure_from_gov` 接受 SUDO/TEE；新增 `close_sudo()`（要求 TEE 已建立，置零 GOV）。测试：Subnet 18/18；新增 `set_next_epoch_captures_side_chain_key`、`ensure_from_gov_accepts_sudo_and_tee`、`close_sudo_hands_over_to_tee`。

### L-10 Proxy/Token 部分接口仅 Codec（设计如此，已关闭）

Proxy 的 `get_implementation`/`get_admin`/`upgrade`/`transfer_admin` 与 Token 的 `withdraw`/`withdraw_erc20` 仅 Codec，按设计只需后端（SCALE）调用，无需 Sol ABI。

### L-13 native/ERC20 共享 nonce（设计如此，已关闭）

`PENDING_WITHDRAWALS` 仅以 `nonce` 为 key，native 与 ERC20 共用；侧链 nonce 为全局唯一序列，共用同一命名空间保证跨资产幂等。

---

## 4. High

> H-01~H-03 已于 2026-12-08 修复，见总表「本轮修复要点」。以下保留原始问题描述与证据。

<a id="h-01"></a>
### H-01 Solidity ABI selector 不匹配，旧 ABI 调用会静默 no-op

**位置**：`revives/Token/src/contract.rs:225-238, 321-356, 387-421, 426-499`
**相关框架代码**：`wrevive-macro/src/attrs.rs:35-57`、`wrevive-macro/src/abi.rs:800-804`

**描述**

Sol 模式的 selector 为 `keccak(Rust 函数名(参数类型))`，宏**不做** snake_case → camelCase 转换，也不去掉 `_sol` 后缀。`cargo expand` 后的真实 dispatch 表：

```rust
4179927943u32 => { token::recharge_sol() }      // 0xf924a387 = keccak("recharge_sol()")
1315883268u32 => { token::owner_sol() }         // 0x4e6ec904 = keccak("owner_sol()")
473180178u32  => { token::to_points_sol(..) }   // 0x1c342812 = keccak("to_points_sol(uint256)")
1663833211u32 => { token::recharge() }          // 0x632c147b = keccak("recharge")  [Codec]
...
_ => { token::fallback(); return; }
```

用 ethers 计算的 Solidity 期望 selector：

```
0x4cddae28  recharge()
0x8da5cb5b  owner()
0xc718a401  toPoints(uint256)
0x8dd808fa  rechargeErc20(address,uint256)
0x71af55ee  claimWithdrawal(uint64)
0x0d43a902  claim_withdrawal_sol(uint64)
```

两组值完全不重叠。未匹配的 selector 会走到 `_ => token::fallback(); return;`；而 `Token::fallback`（`L502-532`）在 `value == 0` 时直接返回，dispatcher 随后 `return` 且不调用 `return_value`，即**交易成功、返回空数据**。

**影响**

- 若沿用旧 Solidity ABI 的前端/relay/网关调用：
  - `claimWithdrawal(nonce)` / `cancelWithdrawal(nonce)` → 静默成功但状态不变，用户无法领取，问题被掩盖；
  - `rechargeErc20(token, amount)` → 静默成功，`transferFrom` 未执行，用户以为充值成功；
  - `owner()` / `toPoints()` / `getERC20List()` → 返回空数据，解码失败或得到零值。
- `recharge()` 带 value 时反而会被 fallback 捕获并记账，行为与 `recharge_impl` 不完全一致（fallback 不校验 `points > 0`），属于“意外可用”。

**边界说明**

若前端/relay 使用本仓库宏生成的 ABI（函数名本来就是 `recharge_sol`、`owner_sol`），调用可正常工作。因此该问题的准确定性是：**不能按旧 Solidity ABI 平滑替换**，而不是“合约不可用”。

**建议**

1. 为每个需要兼容的函数加显式 selector：
   `#[revive(message, sol, selector = 0x4cddae28)]`（宏已支持，见 `attrs.rs:224`）。
2. 或直接使用 Solidity 同名函数（camelCase），并 `#[allow(non_snake_case)]`。
3. 建立一份 selector 对照表并加入回归测试，确保与 `Token.sol` 的 ABI 一致。

**复核补充（2026-12-08）**：探针通过 crate 根 `call()` 直接分发验证：`0x4cddae28`（Solidity `recharge()`）+ value 0 → nonce 不变（落到 fallback 空返回）；`0xf924a387`（`recharge_sol()`）+ value 1e15 → nonce +1（命中实际函数）。

**实证（v1.4）**：`target/token.sol.abi.json` 中函数名直接是 `recharge_sol`、`recharge_erc20`、`to_points_sol`…（snake_case），ABI 对应的 selector 即基于这些名字，与 Solidity 的 camelCase 签名不一致。

---

<a id="h-02"></a>
### H-02 `secret_deposit` 资金永久锁定，且阻止节点注销

**位置**
- `revives/Subnet/src/contract.rs:344-365`（`secret_deposit`）
- `revives/Subnet/src/contract.rs:400-402`（`secret_delete` 的抵押校验）

**描述**

`secret_deposit` 会把 `env().value_transferred()` 累加到 `SECRET_MORTGAGES`：

```rust
let transferred = env().value_transferred();
ensure!(transferred >= deposit, Error::DepositNotEnough);
let new_amount = amount.wrapping_add(transferred);
SECRET_MORTGAGES.set(&id, &amount);
```

但合约内**没有任何** `secret_unmortgage` / `slash_secret_mortgage`，`SECRET_MORTGAGES` 只有增加、没有减少的路径。而 `secret_delete` 要求：

```rust
if SECRET_MORTGAGES.get(&id).unwrap_or(U256::ZERO) != U256::ZERO {
    return Err(Error::NodeIsRunning);
}
```

**影响**

- 任何调用过 `secret_deposit` 的节点，抵押资金永远无法取回；
- 该节点永远无法注销（`secret_delete` 恒失败）；
- 与 `README.md:76`（“stake 必须为 0 才能注销”）自相矛盾；
- 若节点被移出验证者集合，抵押仍被锁死；
- `secret_deposit` 不检查 `terminal_block`，已注销节点仍可继续存入，进一步锁定资金。

此外，`secret_deposit` 未标记 `payable`（`L345` 为 `#[revive(message, write)]`），ABI 会标为 `nonpayable`，标准 EVM 工具不会给它附 value。运行时虽不拦截（`payable` 仅元数据），但正常前端无法完成充值。

**建议**

1. 新增 `secret_unmortgage(id, amount)`（仅 owner，且节点非 running/pending），从合约余额退回。
2. 新增治理罚没接口 `slash_secret_mortgage(id, amount, to)`，与 `worker` 的设计对齐。
3. 给 `secret_deposit` 加 `payable`。
4. 明确 `deposit` 参数语义：当前仅作为 `transferred` 的下界，实际记录的是 `transferred`（与 README“记录实际转入金额”一致，但建议文档写清）。

**复核补充（2026-12-08）**：探针确认附 value 抵押成功后 `secret_delete` 恒返回 `NodeIsRunning`；不附 value 时 `secret_deposit` 返回 `DepositNotEnough`；合约内无减少抵押的接口。

---

<a id="h-03"></a>
### H-03 `secret_register` 无每地址去重；首个节点零门槛进入验证者集合

**位置**：`revives/Subnet/src/contract.rs:241-293`

**描述**

1. 文档注释（`L247`）声称“每个地址限注册一个 Secret 节点”，但实现中**没有任何 `owner → id` 的唯一性校验**。任意地址可无限注册节点，造成存储膨胀与 Sybil。
2. `L286-291`：`id == 0` 的节点无需抵押、无需 `validator_join`（gov）审批，直接被写入：

```rust
if id == 0 {
    RUNNING_VALIDATORS.set(&0u64, &1u32);
    RUNNING_VALIDATOR_IDS.set(&vec![0u64]);
}
```

**影响**

- 攻击者可抢注第一个节点，零成本获得初始验证者权重 1；
- 无去重导致 `secrets()` 可被大量垃圾节点撑大（结合 `secrets()` 的全量遍历，见 M-02 的同类问题）；
- 与 README 的“BLS key required / 每地址一个”设计不一致。

**建议**

1. 增加 `Mapping<Address, u64>`（owner → node id）并校验 `is_none()`；
2. 移除 `id == 0` 的自动晋升，改为与其它节点一致的 `validator_join`（gov）流程；
3. 若必须保留 bootstrap 逻辑，增加抵押/白名单约束。

**复核补充（2026-12-08）**：探针确认同一 owner 连续注册两次得到 id 0/1，且 `validators()` 立即包含 id0、power=1（无需抵押或 `validator_join`）。

---

## 5. Medium

> M-01~M-10 已于 2026-12-08 修复（M-02 由 M-10 覆盖），见总表「本轮修复要点」。以下保留原始问题描述与证据。

<a id="m-01"></a>
### M-01 Subnet 单元测试 8/15 失败

**位置**：`revives/Subnet/src/tests.rs`（`L104/134/155/174/191/206/232/253`）

**证据**

```
test result: FAILED. 7 passed; 8 failed
called `Result::unwrap()` on an `Err` value: InvalidBlsKey
```

`secret_register` 在 `contract.rs:268` 要求 `!bls.is_empty()`，测试仍传 `vec![]`。

**建议**：测试传入合法 BLS 字节；并为 `secret_deposit` 增加真实断言（当前 `L174` 用 `let _ =` 忽略返回值）。

**修复记录（2026-12-08）**：已在 `revives/Subnet/src/tests.rs` 增加 `bls_key()`（48 字节非空），并把 9 处 `secret_register` 的 `bls` 参数从 `vec![]` 改为 `bls_key()`；`cargo test -p subnet` → **15 passed, 0 failed**。`secret_deposit_by_owner` 仍使用 `let _ =`（L-09 待处理，不在本次修复范围）。

---

<a id="m-02"></a>
### M-02 `get_events` 无上界循环

**位置**：`revives/Token/src/contract.rs:247-260`

**描述**

```rust
let end = if to == 0 { EVENT_NONCE.get().unwrap_or(0u64) } else { to };
for n in from..=end { ... }
```

未将 `end` 夹到当前 `EVENT_NONCE`。传 `to = u64::MAX` 会遍历约 `1.8e19` 次并逐次读存储。

**对照**：`Token.sol:300-305` 会 `if (end > _eventNonce) end = _eventNonce;`。

**建议**：`let end = if to == 0 { nonce } else { to.min(nonce) };`，并考虑单次查询上限。

---

<a id="m-03"></a>
### M-03 fallback 的 ABI `stateMutability` 被宏错误生成（Token/Proxy 均为 nonpayable）

**位置**
- 宏：`wrevive-macro/src/contract.rs:124`、`wrevive-macro/src/abi.rs:856`
- 合约：`revives/Token/src/contract.rs:502`、`revives/Proxy/src/contract.rs:65`

**描述**

`contract.rs` 在处理 fallback 时先执行 `f.attrs = strip_revive_attrs(&f.attrs)`（`L124`），再把 `f` 存入 `fallback_fn`；`emit_sol_abi` 随后对该已剥离属性的 `fb.attrs` 调用：

```rust
let is_payable = attrs::has_revive_mutates(&fb.attrs); // 检查的是 `write`，且 attrs 已被清空
```

因此该判断**恒为 false**：

- `Token` 的 `#[revive(fallback, payable)]`（`Token:502`）在 ABI 中是 `nonpayable`；
- `Proxy` 的 `#[revive(fallback)]`（`Proxy:65`）同样是 `nonpayable`。

`payable` 属性对 fallback 的 ABI 没有任何效果。运行时不会拦截 value（宏的 `codegen` 无 payable 校验），所以原始调用仍可携带 value 进入 fallback；但按 ABI 生成的钱包/ethers 会认为 fallback 不可支付。

**影响**：用户通过标准 EVM 工具向 Token/Proxy 地址直接转账（期望触发 fallback 充值）会被拒绝；只能调用 `recharge()`/`recharge_sol()`。

**建议**

1. 在 `strip_revive_attrs` **之前**捕获 `is_revive_payable`，把 `Option<(ItemFn, bool)>` 传给 `emit_sol_abi`；
2. 或在 `emit_sol_abi` 中使用未剥离的 fallback attrs；
3. 增加 ABI 回归测试，断言 fallback 为 `payable`。

**修正记录（v1.3）**：v1.0~v1.2 曾建议「给 Proxy fallback 加 `payable`」；复核宏后确认该建议无效（attrs 在 ABI 生成前已被剥离），已改为修宏。

**实证（v1.4）**：`target/token.sol.abi.json` 的 fallback 实际为 `{ "stateMutability": "nonpayable", "type": "fallback" }`，而 `recharge_sol` 为 `"payable"`——证明 message 的 payable 正常，只有 fallback 被错误生成。Proxy 当前没有 `sol` 函数，`emit_sol_abi` 会跳过，未生成 `proxy.sol.abi.json`；若后续给 Proxy 加 `sol` 函数，其 fallback 也会是 `nonpayable`。

---

<a id="m-04"></a>
### M-04 待提现路径的协议费未结算，且无紧急提取

**位置**
- `revives/Token/src/contract.rs:589-630`（`withdraw_impl` 余额不足分支）
- `revives/Token/src/contract.rs:703-747`（`withdraw_erc20_impl` 余额不足分支）

**描述**

余额不足时只记录 `net_amount`（已扣 fee），但 `fee` 从未转给 `SUBNET`；后续 `claim_withdrawal_sol` 也只转 `amount`（= 净额）。结果 `fee` 永久滞留合约。

Rust 版还**没有** Solidity 的 `emergencyWithdraw` / `emergencyWithdrawErc20`（`Token.sol:234-246`），滞留资金无法取回。

**建议**

1. 在 pending 记录中同时保存 fee，claim 时转给 `SUBNET`；或
2. 明确“pending 不收手续费”并调整 `net_amount` 计算；
3. 补 owner-only 紧急提取接口。

**复核补充（2026-12-08）**：探针确认 pending 记录金额为净额（unit=1/rate=1、1000 积分 → 950），fee=50 未单独记录，`claim` 只转 `pending.amount`。off_chain 的 `balance()` 恒为 0、`transfer` 为 no-op，无法观测真实转账；因此“fee 未转给 SUBNET / 无 emergencyWithdraw”以代码与 grep 为准。

---

<a id="m-05"></a>
### M-05 `set_erc20_token` 允许 `rate = 0`，提现时除零

**位置**：`revives/Token/src/contract.rs:182-201`、`L696`

**描述**：`set_erc20_token` 只校验 `unit > 0`，未校验 `rate > 0`；`withdraw_erc20_impl` 的 `points * unit / rate` 在 `rate == 0` 时 panic/abort。

**说明**：Solidity 原版（`Token.sol:163-172`）同样缺失该校验，属迁移继承缺陷。

**建议**：`ensure!(rate > U256::ZERO, Error::AmountMustBeGreaterThanZero)`。

**复核补充（2026-12-08）**：探针确认 `set_erc20_token(rate=0)` 返回 Ok；随后 `withdraw_erc20` panic（`attempt to divide by zero`，ruint 1.18.0）。

---

<a id="m-06"></a>
### M-06 ERC20 返回值解析过严

**位置**：`revives/Token/src/contract.rs:815-843`

**描述**：`call_erc20` 要求返回数据 ≥ 32 字节，且 `buf[31] != 0` 才算成功。对**成功但不返回数据**的 ERC20（部分非标准 token）会误判失败并 revert。

**建议**：

```rust
if len == 0 { return Ok(()); }        // 无返回值视为成功
if len < 32 { return Err(...); }
// 解析 bool
```

**复核补充（2026-12-08）**：用注册的 mock 派发器模拟“成功但不返回数据”的 ERC20，`recharge_erc20` 返回 `ERC20TransferFailed`，确认 `len < 32` 分支。真实 token 是否返回数据取决于其实现。

---

<a id="m-07"></a>
### M-07 `calc_new_validators` 未清理被移除节点的权重

**位置**：`revives/Subnet/src/contract.rs:599-632`（关键 `L622-625`）

**描述**

`runnings` 中权重为 0 的节点被 `retain` 掉后，只对保留节点写回 `RUNNING_VALIDATORS`，**未 `clear` 被移除节点的旧权重**。该 id 已从 `RUNNING_VALIDATOR_IDS` 移除，因此 `validators()` 不会返回它，但 `secret_update`（`L319`）用 `RUNNING_VALIDATORS.get(&id).unwrap_or(0) > 0` 判断“是否活跃”，会把已移除节点误判为运行中，永久禁止其修改 IP。

**建议**：在合并阶段对 `ppow == 0` 的 id 执行 `RUNNING_VALIDATORS.clear(&id)`。

**复核补充（2026-12-08）**：探针确认 epoch 推进后 `validators()` 为空（已从 `RUNNING_VALIDATOR_IDS` 移除），但 owner `secret_update` 改 IP 仍返回 `WorkerStatusNotReady`（`RUNNING_VALIDATORS[0]` 残留 1）。

---

<a id="m-08"></a>
### M-08 `claim_withdrawal_sol` 违反检查-生效-交互顺序

**位置**：`revives/Token/src/contract.rs:439-466`

**描述**：先执行外部转账（`L457`/`L462`），最后才把 `status` 改为 `DONE`（`L465`）。

**当前可利用性**：`env().transfer` 与 `call_erc20` 均使用 `CallFlags::empty()`（未设 `ALLOW_REENTRY`），运行时禁止重入，因此当前不可利用。但这是脆弱写法，依赖框架默认行为。

**建议**：先置 `status = DONE` 再转账，或使用框架的 `#[non_reentrant]`。

---

<a id="m-09"></a>
### M-09 fallback 充值不校验 `points > 0`

**位置**：`revives/Token/src/contract.rs:502-532`

**描述**：`fallback` 对任意 `value > 0` 都计算并发出 `Recharge` 事件，不校验 `points > 0`；而 `recharge_impl`（`L552`）有 `ensure!(points > 0, ...)`。极小额充值会产生 `points = 0` 的事件，资金留存合约。

**建议**：与 `recharge_impl` 保持一致，`points == 0` 时 revert 或忽略。

---

<a id="m-10"></a>
### M-10 `secrets()` / `code_versions()` / `get_events` 无界遍历 + 64KB 分配器（已修复）

**位置**
- `revives/Subnet/src/contract.rs:226-239`（`secrets`）
- `revives/Subnet/src/contract.rs:667-670`（`code_versions`）
- `revives/Token/src/contract.rs:247-260`（`get_events`）
- 分配器：`revives/Subnet/src/contract.rs:9-11`、`revives/Token/src/contract.rs:17-19`、`revives/Proxy/src/contract.rs:6-8`（`BumpAllocator<65536>`）

**描述**

`secrets()` 遍历 `0..NEXT_SECRET_ID`，把所有节点收进 `Vec` 后才 `truncate(10000)`；`SecretNode` 的 `name`、`bls`、`ip.domain` 长度均无上限（`secret_register` 也未限制）。在 64KB bump allocator 下，节点数量或字段足够大时，构造 `Vec` 会耗尽堆并 abort。`code_versions()` 与 `get_events(from, huge)` 同类；结合 H-03 的无限注册，攻击者可放大该问题。通过 Proxy 调用时，Proxy fallback 还会按 `return_data_size` 再分配一份完整返回数据（`Proxy:86-89`），进一步放大 64KB 堆压力。

**影响**：查询 DoS——relay/前端无法读取 `secrets()` / `get_events()`；若被其他合约调用，会连带消耗其 gas。

**建议**

1. `secret_register` 限制 `name` / `bls` / `domain` 最大长度；
2. 改为有界返回：`secrets(limit)` / `code_versions(limit)`，`limit` 上限 `MAX_QUERY_ITEMS = 100`；
3. `get_events(from, to, limit)`：先 clamp `to <= nonce`，再按 `limit` 截断；
4. 评估增大或按需分配 bump allocator。

**修复记录（2026-12-08）**：`secrets(limit)`、`code_versions(limit)`、`get_events(from, to, limit)` 已改为有界查询，`limit` clamp 到 `MAX_QUERY_ITEMS = 100`；`secrets` 只取最新 `limit` 个，`get_events` 先 clamp `to <= nonce` 再截断。测试：Subnet 19/19、Token 62/62；新增 `secrets_and_code_versions_are_bounded`、`get_events_is_bounded`。

---

<a id="low"></a>
## 6. Low / Info

| ID | 位置 | 描述 | 建议 |
|---|---|---|---|
| L-01 | `Subnet:182-193`、`L226-239` | `boot_nodes()` / `secrets()` 不检查 `terminal_block`，已注销节点仍返回 | 过滤 `terminal_block.is_none()` |
| L-02 | `Proxy:50-62` | `upgrade` 允许 `implementation = 0`（brick）；`transfer_admin` 允许转给 0（永久放弃） | 增加零地址校验 |
| L-03 | `Token:412-421` | `get_erc20_list_sol` 返回 `(address,bool,uint256,uint256)[]`（ABI 实测为 `tuple[]`），Solidity 原版返回 4 个并行数组 | 改为 4 个数组或明确 ABI 变更 |
| L-04 | `Token:771-782` | 只写 `EventRecord` 存储，不产生 EVM log；Solidity 版同时 emit `Recharged`/`Withdrawn` 等 | 文档说明索引器需轮询；或补日志 |
| L-05 | `Token` sol 集合 | 缺少 `toValue`（积分→原生币）等 Solidity 视图 | 补 `to_value_sol` 并映射 selector |
| L-06 | `Subnet:384-406` | `secret_delete` 只设 `terminal_block`，不清理 `SECRETS`；可重复调用覆盖时间；`secret_update` 也不检查 `terminal_block`，已注销节点仍可改名/改端口 | 增加已注销判断 |
| L-07 | `Subnet:546-547` | `epoch + 1` 为 `u32`，release 下 `overflow-checks = false` 会回绕（理论上） | 使用 `saturating_add`/`checked_add` |
| L-08 | `README.md:61-70` | 文档描述 `set_region`/`worker_*`/`slash_worker_mortgage`，但 `revives/Subnet` 未实现 | 更新文档或补实现 |
| L-09 | `Subnet/tests.rs:174` | `secret_deposit` 测试用 `let _ =` 忽略结果，未验证抵押状态 | 增加读取接口与断言 |
| L-11 | `Token:105-111`、`Proxy:28-33` | `init(Some(zero))` / `new(impl, Some(zero))` 未校验零地址，可永久将 owner/admin 设为 0（Token 无转移 owner 接口；Proxy admin 为 0 时无法再调用 `transfer_admin`） | 拒绝零地址，或提供显式 renounce |
| L-12 | `Token:646-660` | fee-on-transfer / rebasing ERC20 按名义 `amount` 记账，未测量实际到账，可能低估抵押/多记积分 | 读取转账前后余额差，或文档声明不支持此类 token |
| L-14 | `Subnet:346-365` | `secret_deposit` 不产生 EventRecord/EVM log，链下无法索引抵押变化 | 补事件 |
| L-15 | `Token:511-519` vs `541-549` | `fallback` 忽略 fee 转账失败、`SUBNET=0` 不报错、`points=0` 仍记账；与 `recharge_impl` 行为不一致 | 统一两条充值路径 |
| L-16 | `Subnet:99-108` | `EpochInfo.now` 是时间戳（`env().now()` / `seal_now`），而 `last_epoch_block` / `epoch_slot` 是区块高度；同一结构体混用两种单位，客户端若用 `now - last_epoch_block` 会算错 | 改名/注释明确单位，或统一为区块高度 |
| L-17 | 宏 `contract.rs:262,555` | `deploy`/`call` 入口把 calldata 截断到 1024 字节；`set_boot_nodes`（>~127 个节点）或 `secret_register`（超长 `name`/`bls`/`domain`）会因输入截断而解码失败 | 提高/参数化上限，并限制输入长度 |
| L-18 | `Token:621-631,738-748` | 余额不足的 pending 提现分支不产生 EventRecord/EVM log（Solidity 版会 emit `Withdrawn(..., PENDING)`）；relay 只能轮询 `get_pending_withdrawal_sol` | 补 `WithdrawalPending` 事件/relay 记录，或文档说明需轮询 |
| L-19 | `Subnet:450-468` | `validator_join` 不检查 `terminal_block`，可把已注销节点重新加入 pending，`calc_new_validators` 会将其复活为 running | 拒绝 `terminal_block.is_some()` |
| L-20 | `Subnet:661-663` | `code_version_len` 返回 `List::len()`（下一个 id），`delete_code_version` 不回退 len；删除后 len 大于实际条数 | 改名 `next_code_version_id` 或返回实际计数 |
| L-21 | 宏 sol 分发（Token 的 sol 函数） | sol 函数返回 `Err` 时 dispatcher 执行 `return_value(REVERT, &[])`，revert data 为空；客户端无法区分错误类型（Solidity 版有 require 字符串） | 将 `Error` 编码进 revert data，或文档说明 |

---

## 7. 附录 A：Selector 对照表

| 功能 | Solidity 签名 | Solidity selector | Rust 函数 | 实际 selector | 是否匹配 |
|---|---|---|---|---|---|
| 充值 | `recharge()` | `0x4cddae28` | `recharge_sol()` | `0xf924a387` | ❌ |
| ERC20 充值 | `rechargeErc20(address,uint256)` | `0x8dd808fa` | `recharge_erc20(address,uint256)` | `0xbed17916` | ❌ |
| 积分换算 | `toPoints(uint256)` | `0xc718a401` | `to_points_sol(uint256)` | `0x1c342812` | ❌ |
| Owner | `owner()` | `0x8da5cb5b` | `owner_sol()` | `0x4e6ec904` | ❌ |
| ERC20 列表 | `getERC20List()` | `0x6657df03` | `get_erc20_list_sol()` | `0x5c0c36b0` | ❌ |
| 领取提现 | `claimWithdrawal(uint64)` | `0x71af55ee` | `claim_withdrawal_sol(uint64)` | `0x0d43a902` | ❌ |
| 取消提现 | `cancelWithdrawal(uint64)` | — | `cancel_withdrawal_sol(uint64)` | — | ❌ |
| 费率查询 | `getRechargeFeeRate()` | — | `get_recharge_fee_rate_sol()` | — | ❌ |
| 反例（Codec） | — | — | `recharge()` | `0x632c147b` = `keccak("recharge")` | ❌ |

> 注：Codec 模式 selector 为 `keccak(函数名)`，Sol 模式为 `keccak(函数名(参数类型))`；两者均与 Solidity 的 `keccak(签名)` 体系不一致，除非显式指定 `selector`。

---

## 8. 附录 B：测试执行原始结果

### Token

```
test result: ok. 60 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

### Subnet

```
failures:
    tests::secret_deposit_by_owner
    tests::secret_register_and_secrets
    tests::secret_register_two_then_secrets
    tests::secret_update_by_owner
    tests::validator_delete_only_by_gov
    tests::validator_join_non_gov_fails
    tests::validator_join_only_by_gov
    tests::validators_after_first_secret_register

test result: FAILED. 7 passed; 8 failed
```

---

## 9. 附录 C：已验证 vs 推断

| 结论 | 性质 | 证据 |
|---|---|---|
| Subnet 8 个测试失败 | 已修复（2026-12-08） | 测试改用 48 字节非空 `bls`；复跑 15 passed |
| Sol selector 与 Solidity 不一致 | 已实证 | `cargo expand` 的 u32 dispatch 常量 + ethers selector 计算 |
| 未匹配 selector 走 fallback 且空返回 | 已实证 | 展开代码 `_ => { token::fallback(); return; }` + fallback 在 `value==0` 时空体 |
| ABI 名称为 Rust 标识符 | 已实证 | `abi.rs:800-804` `let name = f.sig.ident.to_string();` |
| `payable` 仅元数据 | 已实证 | `codegen.rs` 无 payable/value 校验 |
| `U256` 溢出会 revert 而非回绕 | 已实证 | `U256` 委托 `ruint` 的 `Add/Mul` |
| 初始化抢跑（Subnet gov / Token owner） | 非问题（2026-12-08 关闭） | 侧链部署时调用 init，失败即合约无效；不设调用者门禁 |
| `set_next_epoch` 捕获侧链多签 | 非问题（2026-12-08 关闭） | GOV=SUDO；TEE 由首次成功 set_next_epoch 捕获；ensure_from_gov 接受两者；Subnet 18/18 |
| `secret_deposit` 锁死 + `secret_delete` 恒失败 | 已实证 | 运行时探针 + grep 无 unmortgage |
| `secret_register` 无去重 + id0 零门槛验证者 | 已实证 | 运行时探针 |
| `calc_new_validators` 权重残留 | 已实证 | 运行时探针（`validators()` 空但改 IP 仍被拒） |
| `get_events` 无上界 | 静态确认 | 代码审查；未运行 `u64::MAX` 循环 |
| `set_erc20_token(rate=0)` 后提现除零 | 已实证 | 运行时探针（ruint 除零 panic） |
| ERC20 无返回值被误判失败 | 已实证（mock） | 运行时探针（mock 派发器无返回数据） |
| fallback 0 积分仍发事件 | 已实证 | 运行时探针（解码 `points == 0`） |
| 已注销节点仍出现在 `secrets`/`boot_nodes` | 已实证 | 运行时探针 |
| Proxy 零地址 `upgrade`/`transfer_admin` | 已实证 | 运行时探针 |
| `secrets()`/`code_versions()`/`get_events` 无界 + 64KB 分配器 | 已修复（2026-12-08） | limit 参数 + `MAX_QUERY_ITEMS=100`；Subnet 19/19、Token 62/62 |
| Proxy/Token 部分接口仅 Codec | 非问题（设计如此） | 部分接口仅后端 SCALE 调用，无需 Sol ABI |
| 零地址 owner/admin | 静态确认 | 代码审查 |
| fee-on-transfer 记账 | 静态确认 | 代码审查 |
| native/ERC20 共享 nonce | 非问题（设计如此） | 侧链 nonce 全局唯一；跨资产共用保证幂等 |
| `secret_deposit` 无事件 | 静态确认 | 代码审查 |
| fallback 与 `recharge_impl` 不一致 | 静态确认 | 代码对照 |
| `EpochInfo` 单位混用 | 静态确认 | 代码 + 框架语义（`now` = `seal_now` 时间戳，`last_epoch_block` = 区块高度） |
| fallback ABI `stateMutability` 恒为 `nonpayable` | 已实证（ABI JSON） | `target/token.sol.abi.json` 中 fallback 为 `nonpayable`；`recharge_sol` 为 `payable` |
| 入口 calldata 1024 字节上限 | 已实证（运行时探针） | 200 节点 `set_boot_nodes` → REVERT；100 节点 → 成功 |
| pending 提现无事件 | 已实证（运行时探针） | `withdraw` 进入 pending 后 `get_latest_nonce()` 不变 |
| `validator_join` 可复活已注销节点 | 已实证（运行时探针） | 注销后 `validator_join` + 推进 epoch，`validators()` 再次返回该节点 |
| `code_version_len` 语义为 next id | 已实证（运行时探针） | 删除唯一版本后 len 仍为 1，`code_versions()` 为空 |
| sol `Err` revert data 为空 | 已实证（运行时探针） | `recharge_sol` value=0 → `ReturnValuePanic(REVERT, [])` |
| 真实链上攻击窗口是否在部署时已打开 | 取决于链高 | 默认 `epoch_slot=72000`；链高 ≥ 72000 时窗口打开 |
| 旧前端确实使用 Solidity ABI | 待确认 | 取决于前端/relay 仓库 |

---

## 10. 修复优先级建议

| 顺序 | 项 | 理由 |
|---|---|---|
| 1 | M-01 修复 Subnet 测试 | 恢复回归能力，防止后续修改引入新问题 |
| 2 | H-01 明确 ABI 策略并补/改 selector | 决定是否兼容旧 Solidity 前端 |
| 3 | H-02 补 `secret_unmortgage` / slash | 避免用户资金永久锁定 |
| 4 | H-03 `secret_register` 去重与 bootstrap 约束 | 防止 Sybil 与零成本验证者 |
| 5 | M-02 ~ M-10 | DoS、状态一致性、工具兼容 |
| 6 | 其余 L 项（不含已关闭的 L-10/L-13） | 最佳实践与文档 |

---

## 11. 附录 D：逐条确认记录（2026-12-08 复核）

> v2.7（2026-12-08）：H-01~H-03、M-01~M-10 已全部修复；本表保留修复前的确认证据。

复核方式说明：

- **运行时探针**：临时在 `tests.rs` 中追加 `#[test]`，使用 off_chain Engine 调用合约函数；验证后已 `git checkout` 还原，仓库测试代码无改动。
- **宏展开**：`cargo expand -p token --lib` 查看实际 dispatch 常量。
- **代码 / grep**：对无法在单测环境模拟的行为（真实余额、真实链高、EVM 日志、ABI 元数据）做静态确认。

| ID | 结论 | 复核方式 | 结果与证据 |
|---|---|---|---|
| C-01 | 非问题（2026-12-08 关闭） | 架构确认 | `init()` 由部署方（SUDO）在部署时调用，失败即合约无效并重部署；不设调用者门禁；移除 `transfer_gov`；Subnet 18/18、Token 61/61。 |
| C-02 | 非问题（2026-12-08 关闭） | 设计确认 | GOV=SUDO；TEE 由首次成功 set_next_epoch 捕获；ensure_from_gov 接受两者；close_sudo 置零 GOV；Subnet 18/18。 |
| H-01 | 确认 | 宏展开 + 运行时探针 | dispatch 常量 `4179927943 = 0xf924a387 = keccak("recharge_sol()")`、`1315883268 = 0x4e6ec904 = keccak("owner_sol()")`；Solidity `recharge()` = `0x4cddae28`。探针：`0x4cddae28` + value 0 → nonce 不变（fallback 空返回）；`0xf924a387` + value 1e15 → nonce +1（命中 `recharge_sol`）。 |
| H-02 | 确认 | 运行时探针 + grep | 不附 value 时 `secret_deposit` 返回 `DepositNotEnough`；附 value 500 后抵押成功，随后 `secret_delete` 两次均返回 `NodeIsRunning`；grep 确认无 `secret_unmortgage` / slash 接口；`secret_deposit` 未标 `payable`。 |
| H-03 | 确认 | 运行时探针 | 同一 owner `[20;20]` 连续 `secret_register` 两次 → id 0、1 均成功；`validators()` 立即包含 id0、power=1（无抵押、无 gov 审批）。 |
| M-01 | 已修复（2026-12-08） | `cargo test` | 9 处 `secret_register` 改用 `bls_key()`；Subnet `15 passed; 0 failed`。 |
| M-02 | 静态确认 | 代码审查 | `end = if to == 0 { nonce } else { to }` 未 clamp；`for n in from..=end`。未运行 `u64::MAX`（会实际挂起）；`Token.sol:300-305` 有 clamp 对照。 |
| M-03 | 已实证（v1.4） | ABI JSON | `target/token.sol.abi.json` 的 fallback 为 `nonpayable`（尽管源码 `payable`）；`recharge_sol` 为 `payable`；Proxy 无 sol 函数，未生成 sol ABI。 |
| M-04 | 部分确认 | 运行时探针 + 代码 | 探针确认 `pending.amount = 950`（净额，fee 50 未单独记录）、非 user 调 `claim` 返回 `OnlyOwner`、user 调在 `balance()==0` 下返回 `InsufficientBalance`。off_chain 的 `balance()` 恒为 0、`transfer` 为 no-op，无法观测真实转账；“fee 未转给 SUBNET / 无 emergencyWithdraw”以代码与 grep 为准。 |
| M-05 | 确认 | 运行时探针 | `set_erc20_token(rate=0)` 返回 Ok；随后 `withdraw_erc20` panic：`attempt to divide by zero`（ruint 1.18.0）。 |
| M-06 | 确认（行为） | 运行时探针 | 注册“成功但不返回数据”的 mock 派发器后，`recharge_erc20` 返回 `ERC20TransferFailed`，确认 `len < 32` 分支。真实 token 行为取决于其实现。 |
| M-07 | 确认 | 运行时探针 | epoch 推进后 `validators()` 为空，但 owner `secret_update` 改 IP 仍返回 `WorkerStatusNotReady`（`RUNNING_VALIDATORS[0]` 残留 1）。 |
| M-08 | 静态确认 | 代码 + 框架 | `claim` 先转账后改 `status`；`CallFlags::empty()` 未设 `ALLOW_REENTRY`，运行时禁止重入，当前不可利用。 |
| M-09 | 确认 | 运行时探针 | `value=1`、默认 `rate=4000`/`unit=1e15` → fallback 发出 `Recharge` 事件，SCALE 解码 `points == 0`。 |
| M-10 | 已修复（2026-12-08） | 运行时探针 | `secrets(limit)` / `code_versions(limit)` / `get_events(from,to,limit)` 有界，上限 100；新增 bounded 测试。 |
| L-01 | 确认 | 运行时探针 | 注销 id1 后 `secrets()` 仍含 `terminal_block = Some(...)` 的记录；`set_boot_nodes([1])` 后 `boot_nodes()` 返回该已注销节点。 |
| L-02 | 确认 | 运行时探针 | `upgrade(0)` 返回 Ok 且 `get_implementation() == 0`；`transfer_admin(0)` 返回 Ok 且 `get_admin() == 0`。 |
| L-03 | 已实证 | ABI JSON | `target/token.sol.abi.json` 中 `get_erc20_list_sol` 输出为 `tuple[]`（address,bool,uint256,uint256）。 |
| L-04 | 确认 | grep | `revives/` 无 `deposit_event` / `log(` 调用；Env trait 提供 `deposit_event`（`env.rs:90`）但未使用。 |
| L-05 | 确认 | grep | 仅内部 `points_to_value`，无 public/sol 版本（无 `to_value_sol`）。 |
| L-06 | 确认 | 运行时探针 | `secret_delete` 第二次调用仍返回 Ok（无 `terminal_block` 已存在的校验）。 |
| L-07 | 静态确认（理论） | 代码审查 | `epoch + 1` 为 `u32`；release `overflow-checks = false`。未构造实际溢出。 |
| L-08 | 确认 | grep | 合约无 `worker_` / `set_region` / `set_asset` / `slash_` 函数；README 有描述。 |
| L-09 | 确认 | 代码审查 | `Subnet/tests.rs:174` 用 `let _ =` 忽略 `secret_deposit` 返回值。 |
| L-10 | 非问题（设计如此） | 设计确认 | 部分接口仅后端（SCALE）调用，无需 Sol ABI；保持现状。 |
| L-11 | 静态确认 | 代码审查 | `owner.unwrap_or(caller)` / `admin.unwrap_or(caller)` 无零地址校验。 |
| L-12 | 静态确认 | 代码审查 | `recharge_erc20_impl` 未读取转账前后余额，直接按 `amount` 计算。 |
| L-13 | 非问题（设计如此） | 设计确认 | 侧链 nonce 全局唯一；native/ERC20 共用同一 `PENDING_WITHDRAWALS` 命名空间是设计，保证跨资产幂等。 |
| L-14 | 静态确认 | 代码审查 | `secret_deposit` 无 `emit_event` / 日志调用。 |
| L-15 | 静态确认 | 代码对照 | `fallback` 忽略 `api.transfer` 结果；`recharge_impl` 返回 `TransferFailed`。 |
| L-16 | 静态确认 | 框架语义 | `env().now()` 对应 `seal_now`（时间戳）；`block_number()` 才是区块高度。`EpochInfo` 同时暴露两者。 |
| L-17 | 已实证 | 运行时探针 | 200 节点 `set_boot_nodes`（>1024B）→ REVERT；100 节点 → 成功。 |
| L-18 | 已实证 | 运行时探针 | pending 分支执行后 `get_latest_nonce()` 不变。 |
| L-19 | 已实证 | 运行时探针 | 注销后 `validator_join` + 推进 epoch，`validators()` 再次返回该节点。 |
| L-20 | 已实证 | 运行时探针 | 删除唯一版本后 `code_version_len()==1`，`code_versions()` 为空。 |
| L-21 | 已实证 | 运行时探针 | `recharge_sol` value=0 → `ReturnValuePanic(REVERT, [])`。 |

**基线复跑**：临时探针还原后，`cargo test -p token` → 60 passed；`cargo test -p subnet` → 7 passed, 8 failed（与复核前一致）。

---

## 12. 声明与限制

- 本次审查基于静态源码、宏展开与单元测试，**未进行链上/测试网部署验证**，也未进行形式化验证或模糊测试。
- 未审查 `evms/` 下的 Solidity 合约（除作为 `Token.sol` 对照基准外），也未审查 `hacks/`、`node.Dockerfile` 等非合约代码。
- `cargo wrevive build -p token` 的 ABI 生成因环境缺少 `HOST` 变量而未输出，selector 结论通过宏展开与 ethers 计算交叉验证。
- 严重级别基于“当前代码 + 默认部署流程”评估；若部署脚本已原子完成初始化、或前端使用本仓库生成的 ABI，部分风险的触发条件会变化，但代码层面的加固仍建议执行。
- 本报告不构成投资建议或安全保证。
