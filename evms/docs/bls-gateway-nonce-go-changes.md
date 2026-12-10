# BLS 网关 nonce 改造 —— Go 侧（tee-node）改动说明

> 对应合约改动：`evms/contracts/BaseBLS.sol`、`evms/contracts/EthBLS.sol`
> 目标：`submit` / `batchSubmit` 增加自增 `nonce`，且 `nonce` 必须参与 BLS 签名与链上验证。
> 本文档中的路径均相对 tee-node 仓库根目录（`apps/tee-node`）。

---

## 0. 一句话结论

合约的签名消息从「`data`」变成「`abi.encode(nonce, data)`」，其中 `nonce` 必须等于网关合约当前 `nonce()+1`。
因此 Go 侧要做三件事：**读合约 nonce → 用含 nonce 的消息做阈值签名 → 把 nonce 一起 pack 进 `submit/batchSubmit`**。
partial-sign（阈值分片签名）阶段与最终 submit 阶段必须使用**完全相同的 nonce 和消息字节**。

---

## 1. 合约新接口（ABI 事实）

编译产物已确认：

**BaseBLS**
```solidity
function submit(uint256 _nonce, bytes data, bytes hmG1, bytes negSig) external;
function batchSubmit(uint256 _nonce, bytes[] datas, bytes hmG1, bytes negSig) external;
function nonce() external view returns (uint256);   // 最近一次成功的 nonce，初始 0
error InvalidNonce();                                 // _nonce != nonce()+1 时 revert
```

**EthBLS**
```solidity
function submit(uint256 _nonce, bytes data, bytes negSig) external;
function batchSubmit(uint256 _nonce, bytes[] datas, bytes negSig) external;
function nonce() external view returns (uint256);
error InvalidNonce();
```

**BLS 签名消息（送入 `BLSSignEIP2537(msg)` 的 `msg`，即 `keccak256(msg)` 前的原文）**
| 调用 | 签名消息 msg |
|---|---|
| `submit` | `abi.encode(uint256 nonce, bytes data)` |
| `batchSubmit` | `abi.encode(uint256 nonce, bytes[] datas)` |

> `BLSSignEIP2537` 内部就是 `hmG1 = MAP_FP_TO_G1(keccak256(msg))`（见 `pkg/dkg/dss_bls12381.go`），
> 所以只要把 `msg` 传成上面的 `abi.encode(...)`，链上 `keccak256(abi.encode(nonce,data))` 就对得上。

---

## 2. 名词区分（务必不要混）

| 名称 | 含义 | 现有出处在哪 |
|---|---|---|
| **账户 nonce** | EVM 交易 nonce（`types.NewTransaction` 的第一个参数） | `sendBLSTx(..., nonce uint64, ...)`、`PendingNonceAt` |
| **网关 nonce**（本次新增） | 网关合约里防重放的 `uint256 nonce` | 合约 `nonce()` / `submit(..._nonce...)` |

两者完全不同。`sendBLSTx` 里的 `uint64 nonce` 逻辑**保持原样**，不要用网关 nonce 去替换它。

---

## 3. 改动清单（按文件）

### 3.1 重新生成 bindings（必须）

`pkg/chains/evm/bindings/bls.go`、`bls_base.go` 由 abigen 从 ABI 生成，当前是旧 ABI（无 nonce 参数）。用仓库脚本重新生成：

```bash
# 在 tee-node 根目录；脚本内部读取 revive-contract 的 artifacts
bash hack/evm/contract.sh
```

生成后应出现：
- `BaseBLSCaller.Nonce(opts)` / `BLS...`（Caller/Transactor 均有）
- `BaseBLSTransactor.Submit(opts, nonce *big.Int, data, hmG1, negSig []byte)`
- `BaseBLSTransactor.BatchSubmit(opts, nonce *big.Int, datas [][]byte, hmG1, negSig []byte)`
- `BLSTransactor.Submit(opts, nonce *big.Int, data, negSig []byte)`（EthBLS，无 hmG1）
- 对应 `BatchSubmit(...)`

> 生成的参数 / 方法名以 abigen 结果为准；本仓库 `SignAndSubmit` 用的是 `blsABI.Pack(...)`，参数名不影响 pack。

### 3.2 `pkg/chains/evm/extrinsic.go` —— 核心改动

#### (a) 新增读网关 nonce 的辅助
```go
func (e *EvmChain) gatewayNonce() (*big.Int, error) {
	e.mu.RLock()
	defer e.mu.RUnlock()
	if e.blsBase != nil {
		return e.blsBase.Nonce(nil)
	}
	if e.bls != nil {
		return e.bls.Nonce(nil)
	}
	return nil, errors.New("BLS contract not configured")
}
```

#### (b) 构造「签名消息」用于 `blsSign`
```go
// 单笔: abi.encode(uint256 nonce, bytes data)
// 批量: abi.encode(uint256 nonce, bytes[] datas)
func encodeNonceMessage(nonce *big.Int, datas [][]byte, isBatch bool) ([]byte, error) {
	uint256T, _ := abi.NewType("uint256", "", nil)
	if isBatch {
		bytesArrT, _ := abi.NewType("bytes[]", "", nil)
		args := abi.Arguments{{Type: uint256T}, {Type: bytesArrT}}
		return args.Pack(nonce, datas)
	}
	bytesT, _ := abi.NewType("bytes", "", nil)
	args := abi.Arguments{{Type: uint256T}, {Type: bytesT}}
	return args.Pack(nonce, datas[0])
}
```

#### (c) `SignAndSubmit` 内改造（关键）

现有逻辑：`sig, negSig, hmG1EIP := e.blsSign(blsSigner, call.EVM.Data)`，然后 pack `submit(data, hmG1, negSig)`。
改为：

```go
// 1) 读合约当前 nonce，取 next = nonce + 1
cur, err := e.gatewayNonce()
if err != nil { return err }
next := new(big.Int).Add(cur, big.NewInt(1))

// 2) 生成带 nonce 的签名消息（与 partial-sign 阶段必须一致，见第 3.3 节）
signedMsg, err := encodeNonceMessage(next, datas, blsFunc == "batchSubmit")
if err != nil { return err }

// 3) 对该消息做 BLS 签名
sig, negSig, hmG1EIP, err := e.blsSign(blsSigner, signedMsg)
if err != nil { return fmt.Errorf("BLS sign: %w", err) }

// 4) pack 时带上 next
if e.blsBase != nil {
	if blsFunc == "batchSubmit" {
		submitData, err = blsABI.Pack("batchSubmit", next, datas, hmG1EIP, negSig)
	} else {
		submitData, err = blsABI.Pack("submit", next, datas[0], hmG1EIP, negSig)
	}
} else {
	if blsFunc == "batchSubmit" {
		submitData, err = blsABI.Pack("batchSubmit", next, datas, negSig)
	} else {
		submitData, err = blsABI.Pack("submit", next, datas[0], negSig)
	}
}
```

注意：`datas` 的判定逻辑（能否从 `call.EVM.Data` 解出 `bytes[]`）保持不变；单笔时 `datas=[call.EVM.Data]`。
`checkAggPubkey`、`sendBLSTx`、日志可保持原样（日志建议多打印一个 `"nonce": next`）。

### 3.3⚠️ 最关键：partial-sign 与 submit 的 nonce 必须一致

阈值签名流程是：**每个验证者先各自 partial-sign 批次消息，聚合后 `SyncToHub` 再 submit**。
若签名消息里含 nonce，则：

- 每个 partial-signer 签的消息必须完全相同（否则分片签名无法聚合）；
- `SyncToHub` 里重建的消息必须与 partial-sign 时的完全相同；
- 且都等于合约期望的 `nonce()+1`。

当前实现的确定性来自：
- `tee-chain/tx_partial_sign.go: sendPartialSignByIds()` → `chain.BatchCall("batch_all", calls)` → `PartialSign(signer, *batchCall)`
- `tee-chain/tx_to_realy.go: buildBatchCallFromIDs()` → 用同样的 `BatchCall("batch_all", calls)` 重建
- `tee-chain/tx_partial_sign_rev.go: SyncToHub()` → `SignAndSubmit`

由于 `BatchCall` 只依赖 `calls`（由 hub call ID 决定），所以天然确定；但**网关 nonce 是链上状态**，各节点各自去读可能读到不同值（区块进度/竞态不同），会直接破坏聚合。

**推荐做法（二选一）：**

**方案 A —— 把 nonce 折进批次数据（改动最小、推荐）**
1. `BatchCall` 增加参数，输出 `call.EVM.Data = abi.encode(uint256 nonce, bytes[] datas)`。
2. 创建批次时（`sendPartialSignByIds`）由协调者读一次 `nonce()` 得 `n=nonce+1`，用它构造 `BatchCall`。
3. 把 `n` 与批次一起持久化（和 `saveBatchCall`/`saveCallIds` 同处，或存进批次结构）。
4. `buildBatchCallFromIDs` 加载持久化的 `n`，重建**完全相同**的 `call.EVM.Data`。
5. `SignAndSubmit` 直接从 `call.EVM.Data` 解出 `(n, datas)`，签名消息 = `call.EVM.Data` 本身（无需再拼），pack 用 `n`。
   —— 这样 `PartialSign` 不用改签名逻辑（它本来就签 `call.EVM.Data`），只需 `BatchCall`/`buildBatchCallFromIDs` 带上 `n`。
   —— 注意：只有**批量路径**的 `call.EVM.Data` 是 `abi.encode(nonce, datas)`；**单笔 submit 路径**的 `call.EVM.Data` 仍是目标 calldata，需按 3.2(b) 单独拼 `abi.encode(nonce, data)` 再签。

**方案 B —— 显式传 nonce**
- 给 `PartialSign` / `BatchCall` / `ChainCall` 增加显式 `nonce` 字段；
- 协调者读 `nonce()` 分配并广播给所有 signer；
- 所有签名者用同一 `n` 构造消息。
- 代价：接口面更大，需改动 `chaintypes.ChainCall` 与多处调用。

**无论哪种方案，都必须处理 nonce 竞争：**
- 若 `submit` 因 `InvalidNonce` revert（说明期间有别的提交已推进 nonce），
  则该批次需要**重新读取 `nonce()`、用新 nonce 重新走一轮 partial-sign + submit**。
- 不能在 partial-sign 之后临时改 nonce：分片签名会失效。
- 建议：同一 `(chainId)` 的 submit 串行化（现有 `SyncToHub` 已是串行/带锁更佳），并加重试队列。

### 3.4 `ChainCall` / `BatchCall` 签名是否需要改

- 方案 A：`BatchCall(method string, calls []ChainCall)` → `BatchCall(method string, calls []ChainCall, nonce *big.Int)`；
  `chaintypes.ChainCall` 不必加字段（nonce 已在 `EVM.Data` 里）。但 `SignAndSubmit` 需要解 `uint256, bytes[]`，注意：
  **单笔 submit 不走 `BatchCall`**，其 `call.EVM.Data` 是目标 calldata，不能直接当 `abi.encode(nonce,data)` 解。单笔路径请单独按 3.2(b) 拼消息。
- 方案 B：需要给 `ChainCall` 加 `Nonce` 字段并在 `SignAndSubmit`/`PartialSign` 读取。

### 3.5 其它 EVM `submit` 调用点

`pkg/chains/revive/*` 是 Substrate 路径，不受影响。
EVM 下若还有直接 `blsABI.Pack("submit", ...)` 的地方（例如测试、`set_next_epoch` 之类单笔提交），都要按新签名补 `nonce`。全局搜索：
```bash
grep -rnE 'Pack\("submit"|Pack\("batchSubmit"|\.Submit\(|\.BatchSubmit\(' --include=*.go .
```

---

## 4. 向量与测试

### 4.1 `ext/blscontract/vectors/vectors.json`
现有向量的 `msgHash = keccak256(data)`（无 nonce），与合约不再匹配。需要让向量生成器对
`abi.encode(nonce, data)` / `abi.encode(nonce, datas)` 生成 `msgHash/hmG1/negSig/pairingInput`。
建议固定 `nonce=1`（或提供 `nonce` 字段），重新 `go test ./ext/blscontract/golang/...` 生成，并同步 tee-node 内的向量测试。

### 4.2 相关单测需更新
- `pkg/chains/evm/extrinsic_test.go`（`SignAndSubmit` 的 pack/签名消息断言）
- `ext/blscontract/golang/vectors_test.go`、`msg_hash_equiv_test.go`、`signpath_equiv_test.go`
- 合约侧 `evms/test/BLS.js` 的 `submit/batchSubmit` 调用要带 nonce（并依赖 4.1 的新向量）

---

## 5. 上线 / 回滚注意事项

- 合约一旦按新 ABI 部署，**旧 Go 客户端会全部被拒**（`HmG1Mismatch`/`BLSSignatureInvalid`/`InvalidNonce`）。合约与客户端必须同版本发布。
- 灰度：可先在 Base Sepolia 演练；确认 `nonce()` 单调、`InvalidNonce` 能被识别并触发重签重试。
- `nonce` 单调不可回退：升级合约请勿重置 `nonce`（否则历史 `(data,negSig)` 可能被复用）。

---

## 6. 验收清单

- [ ] `hack/evm/contract.sh` 重新生成 bindings，`Nonce()` / 新 `Submit` / 新 `BatchSubmit` 可用。
- [ ] `SignAndSubmit`：读 `nonce()`、签名消息 = `abi.encode(nonce, data|datas)`、pack 带 nonce。
- [ ] partial-sign 与 `SyncToHub` 使用**同一 nonce 与同一消息字节**（方案 A/B 落地）。
- [ ] `InvalidNonce` 触发「重读 nonce → 重签 → 重提」的重试逻辑。
- [ ] `vectors.json` 与新消息格式一致，`go test ./...` 通过。
- [ ] `evms/test/BLS.js`（Base fork）通过，含「同 nonce 二次提交被拒」用例。
- [ ] 端到端：Base Sepolia 上一笔提现 `WithdrawalDone`，`nonce()` +1。
