# BLS 网关 nonce 升级 —— 升级后需要修改的代码清单

> 日期：2026-12-13
> 背景：合约 `evms/contracts/BaseBLS.sol`、`EthBLS.sol` 已升级为 nonce ABI ——
> `submit` / `batchSubmit` 新增首个参数 `uint256 _nonce`，要求 `_nonce == nonce() + 1`，
> 且 `nonce` 必须参与 BLS 签名与链上验证（签名消息变为 `abi.encode(nonce, data)` / `abi.encode(nonce, datas)`）。
>
> 设计背景与原理见：`evms/docs/bls-gateway-nonce-go-changes.md`。
> 本文件是**升级后需要改哪些代码**的逐处落地记录（file:line 仅作定位参考，以实际版本为准）。

---

## 1. 合约侧已完成（供参考，不需再改）

```solidity
// BaseBLS
function submit(uint256 _nonce, bytes data, bytes hmG1, bytes negSig) external;
function batchSubmit(uint256 _nonce, bytes[] datas, bytes hmG1, bytes negSig) external;
function nonce() external view returns (uint256);   // 初始 0；必须传 nonce()+1
error InvalidNonce();

// EthBLS
function submit(uint256 _nonce, bytes data, bytes negSig) external;
function batchSubmit(uint256 _nonce, bytes[] datas, bytes negSig) external;
function nonce() external view returns (uint256);
error InvalidNonce();
```

签名消息（送入 `BLSSignEIP2537(msg)` 的原文）：

| 调用 | 签名消息 msg |
|---|---|
| `submit` | `abi.encode(uint256 nonce, bytes data)` |
| `batchSubmit` | `abi.encode(uint256 nonce, bytes[] datas)` |

**账户 nonce ≠ 网关 nonce**：`sendBLSTx` 里的 `uint64 nonce` 是 EVM 交易 nonce，与网关 `nonce()` 无关，不要混用。

---

## 2. tee-node / Go

| # | 文件 | 位置 | 要改的代码 |
|---|---|---|---|
| G1 | `pkg/chains/evm/bindings/bls.go`、`bls_base.go` | — | 重新生成（`bash hack/evm/contract.sh`），获得 `Nonce()` 与新 `Submit/BatchSubmit` |
| G2 | `pkg/chains/evm/extrinsic.go` | `SignAndSubmit` L543/545/556/558 | `Pack` 首参增加 `nonce`（见 2.1） |
| G3 | `pkg/chains/evm/extrinsic.go` | `SignAndSubmit` 签名处（约 L519） | 签名消息由 `call.EVM.Data` 改为 `abi.encode(nonce, data/datas)`（见 2.2） |
| G4 | `pkg/chains/evm/extrinsic.go` | `PartialSign` L309-310 | partial-sign 的消息必须是含 nonce 的（方案 A 无需改此函数） |
| G5 | `pkg/chains/evm/extrinsic.go` | `BatchCall`（约 L150-165） | 增加 `nonce` 入参，输出 `abi.encode(nonce, datas)`（见 2.3） |
| G6 | `tee-chain/tx_partial_sign.go` | `sendPartialSignByIds` | 读网关 `nonce()+1`，传给 `BatchCall`；nonce 随批次持久化 |
| G7 | `tee-chain/tx_to_realy.go` | `buildBatchCallFromIDs` | 加载持久化的 nonce，传给 `BatchCall`（保证与 partial-sign 完全相同） |
| G8 | `tee-chain/tx_partial_sign_rev.go` | `SyncToHub` | 处理 `InvalidNonce`：重读 nonce → 重新 partial-sign → 重提 |

### 2.1 G2 — `Pack` 增加 nonce（`extrinsic.go` L543-558）

改动前：
```go
if blsFunc == "batchSubmit" {
    submitData, err = blsABI.Pack("batchSubmit", datas, hmG1EIP, negSig)
} else {
    submitData, err = blsABI.Pack("submit", datas[0], hmG1EIP, negSig)
}
// ... else 分支（EthBLS）
if blsFunc == "batchSubmit" {
    submitData, err = blsABI.Pack("batchSubmit", datas, negSig)
} else {
    submitData, err = blsABI.Pack("submit", datas[0], negSig)
}
```

改动后（`next` 为网关 `nonce()+1`，`*big.Int`）：
```go
if blsFunc == "batchSubmit" {
    submitData, err = blsABI.Pack("batchSubmit", next, datas, hmG1EIP, negSig)
} else {
    submitData, err = blsABI.Pack("submit", next, datas[0], hmG1EIP, negSig)
}
// ... else 分支（EthBLS）
if blsFunc == "batchSubmit" {
    submitData, err = blsABI.Pack("batchSubmit", next, datas, negSig)
} else {
    submitData, err = blsABI.Pack("submit", next, datas[0], negSig)
}
```

### 2.2 G3 — 签名消息含 nonce（`extrinsic.go` `SignAndSubmit`）

改动前：
```go
sig, negSig, hmG1EIP, err := e.blsSign(blsSigner, call.EVM.Data)
```

改动后：
```go
cur, err := e.gatewayNonce()          // 新增 helper：读 e.bls / e.blsBase 的 Nonce(nil)
if err != nil { return err }
next := new(big.Int).Add(cur, big.NewInt(1))
signedMsg, err := encodeNonceMessage(next, datas, blsFunc == "batchSubmit")
if err != nil { return err }
sig, negSig, hmG1EIP, err := e.blsSign(blsSigner, signedMsg)
```

需要新增的两个 helper：
```go
func (e *EvmChain) gatewayNonce() (*big.Int, error) {
    e.mu.RLock()
    defer e.mu.RUnlock()
    if e.blsBase != nil { return e.blsBase.Nonce(nil) }
    if e.bls != nil { return e.bls.Nonce(nil) }
    return nil, errors.New("BLS contract not configured")
}

// 单笔: abi.encode(uint256 nonce, bytes data)
// 批量: abi.encode(uint256 nonce, bytes[] datas)
func encodeNonceMessage(nonce *big.Int, datas [][]byte, isBatch bool) ([]byte, error) {
    uint256T, _ := abi.NewType("uint256", "", nil)
    if isBatch {
        bytesArrT, _ := abi.NewType("bytes[]", "", nil)
        return abi.Arguments{{Type: uint256T}, {Type: bytesArrT}}.Pack(nonce, datas)
    }
    bytesT, _ := abi.NewType("bytes", "", nil)
    return abi.Arguments{{Type: uint256T}, {Type: bytesT}}.Pack(nonce, datas[0])
}
```

### 2.3 G5 — `BatchCall` 折入 nonce（推荐方案 A）

改动前：
```go
func (e *EvmChain) BatchCall(method string, calls []chaintypes.ChainCall) (*chaintypes.ChainCall, error) {
    datas := make([][]byte, len(calls))
    // ...
    args := abi.Arguments{{Type: bytesArrType}}
    data, err := args.Pack(datas)
    // return ChainCall{EVM.Data: data}
}
```

改动后：
```go
func (e *EvmChain) BatchCall(method string, calls []chaintypes.ChainCall, nonce *big.Int) (*chaintypes.ChainCall, error) {
    datas := make([][]byte, len(calls))
    // ...
    uint256T, _ := abi.NewType("uint256", "", nil)
    bytesArrT, _ := abi.NewType("bytes[]", "", nil)
    args := abi.Arguments{{Type: uint256T}, {Type: bytesArrT}}
    data, err := args.Pack(nonce, datas)   // = abi.encode(nonce, datas)，即签名消息
    // return ChainCall{EVM.Data: data}
}
```

> 采用方案 A 后，`PartialSign` 仍签 `call.EVM.Data`（此时已是 `abi.encode(nonce,datas)`），G4 无需改动；
> `SignAndSubmit` 也可直接对 `call.EVM.Data` 签名。若改用方案 B（显式传 nonce），则 G4/G5 均需显式加 nonce 参数。
> **关键**：partial-sign 与 `SyncToHub` 必须使用同一 nonce、同一消息字节；nonce 需随批次持久化（G6/G7），并在 `InvalidNonce` 时重读重签重提（G8）。

---

## 3. revive-contract / evms（测试、脚本、文档）

| # | 文件 | 位置 | 要改的代码 |
|---|---|---|---|
| E1 | `evms/test/BLS.js` | L128/138/209/223/235 | `submit/batchSubmit` 加 nonce 首参（见 3.1）；向量需重新生成 |
| E2 | `evms/hack/base/gas_report.js` | L64/67/86/91 | 同上（加 nonce 首参） |
| E3 | `evms/hack/base/README.md` | L11 | ABI 说明 `submit(data, hmG1, negSig)` → `submit(nonce, data, hmG1, negSig)` |
| E4 | `evms/docs/base-integration-plan.md` | 多处 | `submit(...)` 签名、`msgHash` 规则（须含 nonce）更新 |

### 3.1 E1 — `BLS.js` 调用点

改动前：
```js
await bls.connect(deployer).submit(v.targetCalldatas[0], v.hmG1, v.negSig);
await bls.connect(deployer).batchSubmit(v.targetCalldatas, v.hmG1, v.negSig);
```

改动后：
```js
const n = (await bls.nonce()) + 1n;   // 每次 +1；同一 beforeEach 内单调
await bls.connect(deployer).submit(n, v.targetCalldatas[0], v.hmG1, v.negSig);
await bls.connect(deployer).batchSubmit(n, v.targetCalldatas, v.hmG1, v.negSig);
```

---

## 4. 向量与单测（tee-node）

| # | 文件 | 要改的代码 |
|---|---|---|
| V1 | `ext/blscontract/vectors/vectors.json` | 对 `abi.encode(nonce,data)` / `abi.encode(nonce,datas)` 重新生成 `msgHash/hmG1/negSig/pairingInput` |
| V2 | `ext/blscontract/golang/vectors.go`（生成器） | 构造签名消息时加入 nonce |
| V3 | `ext/blscontract/golang/vectors_test.go`、`msg_hash_equiv_test.go`、`signpath_equiv_test.go` | 期望的 `msgHash` 改为含 nonce 的 keccak |
| V4 | `pkg/chains/evm/extrinsic_test.go` | `SignAndSubmit` 的 pack / 签名消息断言补 nonce |

---

## 5. 明确不需要改（确认）

- `pkg/chains/evm/extrinsic.go: sendBLSTx` —— 其中的 `nonce uint64` 是 **EVM 账户 nonce**，与网关 nonce 无关，保持原样。
- `pkg/chains/evm/extrinsic.go: checkAggPubkey` —— 逻辑不变（只用 `AggPubkey()`）。
- `pkg/chains/revive/*` —— Substrate 路径，不受影响。

---

## 6. 验收清单

- [ ] `hack/evm/contract.sh` 重新生成 bindings，`Nonce()` / 新 `Submit` / 新 `BatchSubmit` 可用。
- [ ] `SignAndSubmit`：读 `nonce()`、签名消息 = `abi.encode(nonce, data|datas)`、pack 带 nonce。
- [ ] partial-sign 与 `SyncToHub` 使用同一 nonce 与同一消息字节（方案 A/B 落地，nonce 随批次持久化）。
- [ ] `InvalidNonce` 触发「重读 nonce → 重签 → 重提」。
- [ ] `vectors.json` 与新消息格式一致，`go test ./...` 通过。
- [ ] `evms/test/BLS.js`（Base fork）通过，含「同 nonce 二次提交被拒」用例。
- [ ] 端到端：Base Sepolia 上一笔提现 `WithdrawalDone`，`nonce()` +1。
