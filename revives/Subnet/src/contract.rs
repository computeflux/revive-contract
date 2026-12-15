//! Subnet 合约 — PolkaVM/wrevive 迁移版
//! 从 inks/Subnet 迁移，使用 wrevive-api + wrevive-macro。

#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

extern crate alloc;

#[cfg(all(not(test), not(feature = "api")))]
#[global_allocator]
static ALLOC: pvm_bump_allocator::BumpAllocator<65536> = pvm_bump_allocator::BumpAllocator::new();

mod datas;
mod errors;

use wrevive_api::*;
use wrevive_macro::{list, mapping, revive_contract, storage};

pub use datas::{EpochInfo, Ip, NodeID, SecretNode};
pub use errors::Error;
pub use primitives::{ensure, ok_or_err};

#[revive_contract]
pub mod subnet {
    use super::*;
    use crate::datas::{CodeVersion, NodeID};
    use crate::{Error, ensure};

    /// SUDO 账户（前期管理，稳定后由 close_sudo 置零）
    const GOV_CONTRACT: Storage<Address> = storage!(b"gov_contract");
    const EPOCH_SLOT: Storage<u32> = storage!(b"epoch_slot");
    const EPOCH: Storage<u32> = storage!(b"epoch");
    const LAST_EPOCH_BLOCK: Storage<BlockNumber> = storage!(b"last_epoch_block");
    /// 真实管理员（侧链多签），首次成功的 set_next_epoch 捕获
    const TEE_CHAIN_MULTI_KEY: Storage<Address> = storage!(b"tee_chain_multi_key");
    const NEXT_SECRET_ID: Storage<u64> = storage!(b"next_secret_id");
    const CODE_VERSIONS: List<u64, CodeVersion> = list!(b"code_versions");
    const SECRET_MORTGAGES: Mapping<u64, U256> = mapping!(b"secret_mortgages");

    const SECRETS: Mapping<u64, SecretNode> = mapping!(b"secrets");
    /// owner → node id（每地址限一个节点）
    const SECRET_OWNERS: Mapping<Address, u64> = mapping!(b"secret_owners");

    const BOOT_NODES: Mapping<u32, u64> = mapping!(b"boot_nodes");
    const BOOT_NODES_LEN: Storage<u32> = storage!(b"boot_nodes_len");

    const RUNNING_VALIDATORS: Mapping<u64, u32> = mapping!(b"running_validators");
    const RUNNING_VALIDATOR_IDS: Storage<Vec<u64>> = storage!(b"running_validator_ids");
    const PENDING_VALIDATORS: Mapping<u64, u32> = mapping!(b"pending_validators");
    const PENDING_VALIDATOR_IDS: Storage<Vec<u64>> = storage!(b"pending_validator_ids");

    /// 单次查询最多返回的条数（防止无界遍历与 64KB 堆耗尽）
    const MAX_QUERY_ITEMS: u32 = 100;

    /// Subnet 合约构造函数。
    ///
    /// 该函数在合约部署时自动调用，创建一个新的 Subnet 合约实例。
    /// 当前实现为空操作，合约的初始化逻辑由 `init` 函数完成。
    ///
    /// # 调用权限
    /// 任何人（由部署器在合约部署时自动调用）。
    ///
    /// # 返回值
    /// - `Ok(())`：构造成功。
    #[revive(constructor)]
    pub fn new() -> Result<(), Error> {
        Ok(())
    }

    /// 初始化 Subnet 合约。
    ///
    /// 设置治理合约地址（调用者自身）、epoch 相关参数、各类 ID 计数器的初始值等。
    /// 该函数只能执行一次，若已初始化则直接返回成功而不做任何修改。
    ///
    /// # 调用权限
    /// 任何人（仅在首次调用时有效，调用者将被记录为治理合约地址）。
    ///
    /// # 返回值
    /// - `Ok(())`：初始化成功或已经初始化过。
    #[revive(message, write)]
    pub fn init() -> Result<(), Error> {
        if GOV_CONTRACT.get().is_some() {
            return Ok(());
        }
        // 部署流程必须保证 deploy+init 原子执行；合约内不设调用者门禁。
        // Deployment must execute deploy+init atomically; no caller gate is enforced here.
        let caller = env().caller();
        GOV_CONTRACT.set(&caller);
        EPOCH_SLOT.set(&72000u32);
        EPOCH.set(&0u32);
        LAST_EPOCH_BLOCK.set(&0u32);
        // GOV_CONTRACT 是 SUDO（前期管理）；TEE_CHAIN_MULTI_KEY 是真实管理员，
        // 由首次成功的 set_next_epoch 捕获（侧链地址）。
        // GOV_CONTRACT is the SUDO account; TEE_CHAIN_MULTI_KEY is the real admin,
        // captured by the first successful set_next_epoch (side chain).
        TEE_CHAIN_MULTI_KEY.set(&Address::zero());
        NEXT_SECRET_ID.set(&0u64);
        Ok(())
    }

    /// 查询当前治理合约地址。
    #[revive(message)]
    pub fn gov() -> Address {
        GOV_CONTRACT.get().unwrap_or(Address::zero())
    }

    /// 关闭 SUDO 账户（`GOV_CONTRACT` 置零），正式把管理权交给侧链。
    /// 需先由侧链通过 `set_next_epoch` 建立 `TEE_CHAIN_MULTI_KEY`。
    #[revive(message, write)]
    pub fn close_sudo() -> Result<(), Error> {
        ensure_from_gov()?;
        ensure!(
            TEE_CHAIN_MULTI_KEY.get().unwrap_or(Address::zero()) != Address::zero(),
            Error::InvalidTeeChainCaller
        );
        GOV_CONTRACT.set(&Address::zero());
        Ok(())
    }

    /// 查询当前的 epoch 信息。
    ///
    /// 返回当前 epoch 编号、epoch 间隔（区块数）、上一个 epoch 的区块高度、
    /// 当前区块时间戳以及侧链多签地址等关键信息。
    ///
    /// # 调用权限
    /// 任何人（只读查询）。
    ///
    /// # 返回值
    /// - `EpochInfo`：包含 epoch 编号、epoch_slot、last_epoch_block、now、tee_chain_pub 的结构体。
    #[revive(message)]
    pub fn epoch_info() -> EpochInfo {
        let now = env().now();
        EpochInfo {
            epoch: EPOCH.get().unwrap_or(0),
            epoch_slot: EPOCH_SLOT.get().unwrap_or(72000),
            last_epoch_block: LAST_EPOCH_BLOCK.get().unwrap_or(0),
            now,
            tee_chain_pub: TEE_CHAIN_MULTI_KEY.get().unwrap_or(Address::zero()),
        }
    }

    /// 设置 epoch 的区块间隔（slot）。
    ///
    /// 修改两次 epoch 切换之间所需经过的区块数量。
    ///
    /// # 调用权限
    /// 仅治理合约（gov）可调用。
    ///
    /// # 参数
    /// - `epoch_slot`：新的 epoch 间隔区块数。
    ///
    /// # 返回值
    /// - `Ok(())`：设置成功。
    /// - `Err(Error::MustCallByMainContract)`：调用者不是治理合约。
    #[revive(message, write)]
    pub fn set_epoch_slot(epoch_slot: u32) -> Result<(), Error> {
        ensure_from_gov()?;
        EPOCH_SLOT.set(&epoch_slot);
        Ok(())
    }

    /// 查询侧链多签地址。
    ///
    /// 返回当前设置的侧链多签公钥地址，用于验证侧链发起的调用。
    ///
    /// # 调用权限
    /// 任何人（只读查询）。
    ///
    /// # 返回值
    /// - `Address`：侧链多签地址，若未设置则返回零地址。
    #[revive(message)]
    pub fn tee_chain_key() -> Address {
        TEE_CHAIN_MULTI_KEY.get().unwrap_or(Address::zero())
    }

    /// 设置引导节点（Boot Nodes）列表。
    ///
    /// 引导节点用于网络发现和初始化连接。传入的节点 ID 列表会自动去重并排序。
    ///
    /// # 调用权限
    /// 仅治理合约（gov）可调用。
    ///
    /// # 参数
    /// - `nodes`：引导节点 ID 列表（Secret Node ID 数组）。
    ///
    /// # 返回值
    /// - `Ok(())`：设置成功。
    /// - `Err(Error::MustCallByMainContract)`：调用者不是治理合约。
    #[revive(message, write)]
    pub fn set_boot_nodes(nodes: Vec<u64>) -> Result<(), Error> {
        ensure_from_gov()?;
        let mut lnodes = nodes;
        lnodes.sort();
        lnodes.dedup();
        let len = lnodes.len() as u32;
        BOOT_NODES_LEN.set(&len);
        for (i, &node_id) in lnodes.iter().enumerate() {
            let k = i as u32;
            BOOT_NODES.set(&k, &node_id);
        }
        Ok(())
    }

    /// 查询当前的引导节点列表。
    ///
    /// 根据 `BOOT_NODES` 中存储的 ID 列表，从 `SECRETS` 映射中查询对应的 SecretNode 详情并返回。
    ///
    /// # 调用权限
    /// 任何人（只读查询）。
    ///
    /// # 返回值
    /// - `Ok(Vec<SecretNode>)`：引导节点的详细信息列表。
    #[revive(message)]
    pub fn boot_nodes() -> Result<Vec<SecretNode>, Error> {
        let len = BOOT_NODES_LEN.get().unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..len {
            if let Some(id) = BOOT_NODES.get(&i) {
                if let Some(node) = SECRETS.get(&id) {
                    out.push(node);
                }
            }
        }
        Ok(out)
    }

    /// 获取当前待处理的 Secret 节点变更列表。
    ///
    /// 返回 pending_secrets 中所有记录，包含 Secret Node ID 和对应的权重（power）。
    /// 这些记录将在下一个 epoch 被合并到运行中的验证者集合。
    ///
    /// # 调用权限
    /// 任何人（只读查询）。
    ///
    /// # 返回值
    /// - `Vec<(u64, u32)>`：待处理 Secret 节点 ID 与权重的列表。
    #[revive(message)]
    pub fn get_pending_secrets() -> Vec<(u64, u32)> {
        let ids = PENDING_VALIDATOR_IDS.get().unwrap_or_default();
        ids.into_iter()
            .map(|id| {
                let power = PENDING_VALIDATORS.get(&id).unwrap_or(0);
                (id, power)
            })
            .collect()
    }

    /// 列出所有已注册的 Secret 节点。
    ///
    /// 返回所有 Secret Node 的 ID 和详细信息，按 ID 降序排列，最多返回 10000 条记录。
    ///
    /// # 调用权限
    /// 任何人（只读查询）。
    ///
    /// # 返回值
    /// - `Vec<(u64, SecretNode)>`：Secret Node ID 与详细信息的列表。
    #[revive(message)]
    pub fn secrets(limit: u32) -> Vec<(u64, SecretNode)> {
        let limit = limit.min(MAX_QUERY_ITEMS) as u64;
        if limit == 0 {
            return Vec::new();
        }
        let next_id = NEXT_SECRET_ID.get().unwrap_or(0);
        // 只取最新的 `limit` 个，避免全量遍历
        let start = next_id.saturating_sub(limit);
        let mut out = Vec::with_capacity((next_id - start) as usize);
        for id in start..next_id {
            if let Some(node) = SECRETS.get(&id) {
                out.push((id, node));
            }
        }
        out.reverse();
        out
    }

    /// 注册一个新的 Secret 节点。
    ///
    /// 调用者成为该 Secret 节点的拥有者。节点初始状态为 0。
    /// 第一个注册的 Secret 节点（id == 0）会自动被加入运行中的验证者集合。
    ///
    /// # 调用权限
    /// 任何人（每个地址限注册一个 Secret 节点）。
    ///
    /// # 参数
    /// - `name`：Secret 节点名称。
    /// - `validator_id`：验证者身份 ID。
    /// - `p2p_id`：P2P 网络身份 ID。
    /// - `ip`：节点 IP 地址。
    /// - `port`：节点服务端口号。
    ///
    /// # 返回值
    /// - `Ok(NodeID)`：新注册的 Secret 节点 ID。
    #[revive(message, write)]
    pub fn secret_register(
        name: Bytes,
        validator_id: AccountId,
        p2p_id: AccountId,
        ip: Ip,
        port: u32,
        bls: Bytes,
    ) -> Result<NodeID, Error> {
        let caller = env().caller();
        ensure!(!bls.is_empty(), Error::InvalidBlsKey);
        ensure!(
            SECRET_OWNERS.get(&caller).is_none(),
            Error::SecretNodeAlreadyExists
        );
        let now = env().block_number();
        let node = SecretNode {
            name,
            owner: caller,
            validator_id,
            p2p_id,
            start_block: now,
            terminal_block: None,
            ip,
            port,
            status: 0,
            bls,
        };
        let id = NEXT_SECRET_ID.get().unwrap_or(0);
        let next = id.checked_add(1).ok_or(Error::NodeNotExist)?;
        NEXT_SECRET_ID.set(&next);
        SECRET_OWNERS.set(&caller, &id);
        SECRETS.set(&id, &node);
        Ok(id)
    }

    /// 更新 Secret 节点的基本信息。
    ///
    /// 允许 Secret 节点拥有者修改节点名称、IP 地址和端口。
    ///
    /// # 调用权限
    /// 仅 Secret 节点拥有者可调用。
    ///
    /// # 参数
    /// - `id`：Secret 节点 ID。
    /// - `name`：新的节点名称。
    /// - `ip`：新的 IP 地址。
    /// - `port`：新的服务端口号。
    ///
    /// # 返回值
    /// - `Ok(())`：更新成功。
    /// - `Err(Error::NodeNotExist)`：节点不存在。
    /// - `Err(Error::WorkerNotOwnedByCaller)`：调用者不是节点拥有者。
    #[revive(message, write)]
    pub fn secret_update(id: NodeID, name: Bytes, ip: Ip, port: u32) -> Result<(), Error> {
        let caller = env().caller();
        let mut node = SECRETS.get(&id).ok_or(Error::NodeNotExist)?;
        ensure!(node.owner == caller, Error::WorkerNotOwnedByCaller);
        // 活跃验证者不允许修改 IP，防止劫持共识网络流量
        // Active validators cannot change IP to prevent hijacking consensus traffic
        if RUNNING_VALIDATORS.get(&id).unwrap_or(0) > 0 {
            ensure!(node.ip == ip, Error::WorkerStatusNotReady);
        }
        node.name = name;
        node.ip = ip;
        node.port = port;
        SECRETS.set(&id, &node);
        Ok(())
    }

    /// 向 Secret 节点追加抵押（存款）。
    ///
    /// Secret 节点拥有者可以增加该节点的抵押金额。注意：此函数目前仅从调用参数中读取金额，
    /// 并未检查实际转账金额，具体存款逻辑可能需要配合前端或其他合约调用。
    ///
    /// # 调用权限
    /// 仅 Secret 节点拥有者可调用。
    ///
    /// # 参数
    /// - `id`：Secret 节点 ID。
    /// - `deposit`：要追加的抵押金额。
    ///
    /// # 返回值
    /// - `Ok(())`：存款成功。
    /// - `Err(Error::NodeNotExist)`：节点不存在。
    /// - `Err(Error::WorkerNotOwnedByCaller)`：调用者不是节点拥有者。
    #[revive(message, write, payable)]
    pub fn secret_deposit(id: NodeID, deposit: U256) -> Result<(), Error> {
        let caller = env().caller();
        let node = SECRETS.get(&id).ok_or(Error::NodeNotExist)?;
        ensure!(node.owner == caller, Error::WorkerNotOwnedByCaller);
        ensure!(node.terminal_block.is_none(), Error::NodeNotExist);
        let transferred = env().value_transferred();
        ensure!(transferred >= deposit, Error::DepositNotEnough);

        let mut amount = SECRET_MORTGAGES.get(&id).unwrap_or(U256::ZERO);
        // 防止 U256 充务溢出回绕：wrapping_add 后若结果小于加数，说明已进位溢出，饱和到 MAX
        // Prevent U256 deposit overflow wrap-around: if wrapping_add result < operand, overflow occurred; saturate at MAX
        let new_amount = amount.wrapping_add(transferred);
        amount = if new_amount < amount {
            U256::MAX
        } else {
            new_amount
        };

        SECRET_MORTGAGES.set(&id, &amount);
        Ok(())
    }

    /// 删除（注销）Secret 节点。
    ///
    /// 将 Secret 节点标记为终止状态（设置 terminal_block）。
    /// 删除前会检查该节点是否处于运行中或待处理列表，且抵押金额必须为 0。
    ///
    /// # 调用权限
    /// 仅 Secret 节点拥有者可调用。
    ///
    /// # 参数
    /// - `id`：要删除的 Secret 节点 ID。
    ///
    /// # 返回值
    /// - `Ok(())`：删除成功。
    /// - `Err(Error::NodeNotExist)`：节点不存在。
    /// - `Err(Error::WorkerNotOwnedByCaller)`：调用者不是节点拥有者。
    /// - `Err(Error::NodeIsRunning)`：节点仍在运行中或有抵押未清。
    #[revive(message, write)]
    pub fn secret_delete(id: NodeID) -> Result<(), Error> {
        let caller = env().caller();
        let mut node = SECRETS.get(&id).ok_or(Error::NodeNotExist)?;
        ensure!(node.owner == caller, Error::WorkerNotOwnedByCaller);
        let running_ids = RUNNING_VALIDATOR_IDS.get().unwrap_or_default();
        for nid in running_ids.iter() {
            if *nid == id {
                return Err(Error::NodeIsRunning);
            }
        }
        let pending_ids = PENDING_VALIDATOR_IDS.get().unwrap_or_default();
        for nid in pending_ids.iter() {
            if *nid == id {
                return Err(Error::NodeIsRunning);
            }
        }
        if SECRET_MORTGAGES.get(&id).unwrap_or(U256::ZERO) != U256::ZERO {
            return Err(Error::NodeIsRunning);
        }
        node.terminal_block = Some(env().block_number());
        SECRETS.set(&id, &node);
        SECRET_OWNERS.clear(&node.owner);
        Ok(())
    }

    /// 查询 Secret 节点抵押余额。
    #[revive(message)]
    pub fn secret_mortgage(id: NodeID) -> U256 {
        SECRET_MORTGAGES.get(&id).unwrap_or(U256::ZERO)
    }

    /// 取回 Secret 节点抵押（仅 owner；节点不得处于运行/待处理状态）。
    #[revive(message, write)]
    pub fn secret_unmortgage(id: NodeID, amount: U256) -> Result<(), Error> {
        let caller = env().caller();
        let node = SECRETS.get(&id).ok_or(Error::NodeNotExist)?;
        ensure!(node.owner == caller, Error::WorkerNotOwnedByCaller);
        ensure!(amount > U256::ZERO, Error::MortgageNotEnough);
        if RUNNING_VALIDATOR_IDS
            .get()
            .unwrap_or_default()
            .iter()
            .any(|n| *n == id)
        {
            return Err(Error::NodeIsRunning);
        }
        if PENDING_VALIDATOR_IDS
            .get()
            .unwrap_or_default()
            .iter()
            .any(|n| *n == id)
        {
            return Err(Error::NodeIsRunning);
        }
        let mortgage = SECRET_MORTGAGES.get(&id).unwrap_or(U256::ZERO);
        ensure!(mortgage >= amount, Error::MortgageNotEnough);
        SECRET_MORTGAGES.set(&id, &(mortgage - amount));
        env()
            .transfer(&caller, &amount)
            .map_err(|_| Error::TransferFailed)?;
        Ok(())
    }

    /// 查询当前运行中的验证者列表。
    ///
    /// 返回当前 epoch 中正在运行的所有 Secret 验证者节点，包含节点 ID、节点详情和权重（power）。
    ///
    /// # 调用权限
    /// 任何人（只读查询）。
    ///
    /// # 返回值
    /// - `Vec<(u64, SecretNode, u32)>`：验证者 ID、节点详情和权重的列表。
    #[revive(message)]
    pub fn validators() -> Vec<(u64, SecretNode, u32)> {
        let ids = RUNNING_VALIDATOR_IDS.get().unwrap_or_default();
        let mut out = Vec::new();
        for id in ids.into_iter() {
            if let Some(power) = RUNNING_VALIDATORS.get(&id) {
                if power == 0 {
                    continue;
                }
                if let Some(node) = SECRETS.get(&id) {
                    out.push((id, node, power));
                }
            }
        }
        out
    }

    /// 将指定 Secret 节点加入验证者集合（待处理）。
    ///
    /// 将目标节点以权重 1 加入 `PENDING_VALIDATORS`。若该节点已在待处理列表中，
    /// 则将其权重设为 1。该变更将在下一个 epoch 生效。
    ///
    /// # 调用权限
    /// 仅治理合约（gov）可调用。
    ///
    /// # 参数
    /// - `id`：要加入验证者集合的 Secret 节点 ID。
    ///
    /// # 返回值
    /// - `Ok(())`：操作成功。
    /// - `Err(Error::MustCallByMainContract)`：调用者不是治理合约。
    /// - `Err(Error::NodeNotExist)`：节点不存在。
    #[revive(message, write)]
    pub fn validator_join(id: NodeID) -> Result<(), Error> {
        ensure_from_gov()?;
        SECRETS.get(&id).ok_or(Error::NodeNotExist)?;
        let mut ids = PENDING_VALIDATOR_IDS.get().unwrap_or_default();
        let mut found = false;
        for existing_id in ids.iter() {
            if *existing_id == id {
                found = true;
                break;
            }
        }
        if !found {
            ids.push(id);
            PENDING_VALIDATOR_IDS.set(&ids);
        }
        // 将待处理节点同步到 PENDING_VALIDATORS，权重默认设为 1（加入）
        // Sync pending node to PENDING_VALIDATORS with default weight 1 (join)
        PENDING_VALIDATORS.set(&id, &1u32);
        Ok(())
    }

    /// 将指定 Secret 节点从验证者集合中移除（待处理）。
    ///
    /// 将目标节点以权重 0 加入 `PENDING_VALIDATORS`。若该节点已在待处理列表中，
    /// 则将其权重设为 0（表示移除）。该变更将在下一个 epoch 生效。
    ///
    /// # 调用权限
    /// 仅治理合约（gov）可调用。
    ///
    /// # 参数
    /// - `id`：要从验证者集合中移除的 Secret 节点 ID。
    ///
    /// # 返回值
    /// - `Ok(())`：操作成功。
    /// - `Err(Error::MustCallByMainContract)`：调用者不是治理合约。
    #[revive(message, write)]
    pub fn validator_delete(id: NodeID) -> Result<(), Error> {
        ensure_from_gov()?;
        // 校验节点存在，与 validator_join 保持一致
        // Verify node exists, consistent with validator_join
        SECRETS.get(&id).ok_or(Error::NodeNotExist)?;
        let mut ids = PENDING_VALIDATOR_IDS.get().unwrap_or_default();
        let mut found = false;
        for existing_id in ids.iter() {
            if *existing_id == id {
                found = true;
                break;
            }
        }
        if !found {
            ids.push(id);
            PENDING_VALIDATOR_IDS.set(&ids);
        }
        PENDING_VALIDATORS.set(&id, &0u32);
        Ok(())
    }

    /// 推进到下一个 epoch 并更新验证者集合。
    ///
    /// 侧链调用此函数来触发 epoch 切换。首次成功调用会将调用者设为真实管理员
    /// （`TEE_CHAIN_MULTI_KEY`，侧链地址），后续仅该地址可调用。
    /// 调用时需满足距离上一个 epoch 已超过 `epoch_slot` 区块数。
    /// epoch 切换后会调用 `calc_new_validators` 合并 pending 列表，更新运行中的验证者集合。
    ///
    /// # 调用权限
    /// 首次成功调用可为任何人（将调用者设为侧链多签）；后续仅该地址可调用。
    ///
    /// # 参数
    /// - `_node_id`：节点 ID（当前未使用，保留用于未来扩展）。
    ///
    /// # 返回值
    /// - `Ok(())`：epoch 切换成功。
    /// - `Err(Error::InvalidTeeChainCaller)`：调用者不是已记录的侧链多签地址。
    /// - `Err(Error::EpochNotExpired)`：当前 epoch 尚未到期。
    #[revive(message, write)]
    pub fn set_next_epoch(_node_id: u64) -> Result<(), Error> {
        let caller = env().caller();
        let now = env().block_number();
        let last_epoch = LAST_EPOCH_BLOCK.get().unwrap_or(0);

        // 首次调用将调用者设为侧链多签地址，后续仅该地址可调用
        // First call sets caller as tee-chain multi-sig address; subsequent calls require this address
        let key = TEE_CHAIN_MULTI_KEY.get().unwrap_or(Address::zero());
        if key == Address::zero() {
            TEE_CHAIN_MULTI_KEY.set(&caller);
        } else {
            ensure!(caller == key, Error::InvalidTeeChainCaller);
        }

        // 校验当前 epoch 是否已到期（距离上次切换达到 epoch_slot 个区块）
        // Verify current epoch has expired (blocks since last switch reached epoch_slot)
        let epoch_slot = EPOCH_SLOT.get().unwrap_or(72000) as u64;
        ensure!(
            (now as u64).saturating_sub(last_epoch as u64) >= epoch_slot,
            Error::EpochNotExpired
        );

        let epoch = EPOCH.get().unwrap_or(0);
        EPOCH.set(&(epoch + 1));
        LAST_EPOCH_BLOCK.set(&now);

        // 推进 epoch 后重新计算验证者集合，合并 pending 和 running 列表
        // Advance epoch and recalculate validator set, merging pending and running lists
        calc_new_validators();
        Ok(())
    }

    /// 查询下一个 epoch 的预期验证者集合。
    ///
    /// 模拟 epoch 切换后的验证者集合：将运行中的验证者与待处理列表合并，
    /// 过滤掉权重为 0 的节点，返回最终的验证者列表。
    /// 此函数仅做模拟计算，不会修改任何状态。
    ///
    /// # 调用权限
    /// 任何人（只读查询）。
    ///
    /// # 返回值
    /// - `Ok(Vec<(u64, SecretNode, u32)>)`：下一个 epoch 的验证者 ID、详情和权重列表。
    /// - `Err(Error::EpochNotExpired)`：当前 epoch 尚未接近到期（距离上次 epoch 不足 `epoch_slot - 5` 个区块）。
    #[revive(message)]
    pub fn next_epoch_validators() -> Result<Vec<(u64, SecretNode, u32)>, Error> {
        let now = env().block_number();
        let last_epoch = LAST_EPOCH_BLOCK.get().unwrap_or(0);
        let epoch_slot = EPOCH_SLOT.get().unwrap_or(72000);
        ensure!(
            (now as u64).saturating_sub(last_epoch as u64) >= (epoch_slot.saturating_sub(5)) as u64,
            Error::EpochNotExpired
        );
        let running_ids = RUNNING_VALIDATOR_IDS.get().unwrap_or_default();
        let pending_ids = PENDING_VALIDATOR_IDS.get().unwrap_or_default();
        let mut runnings: Vec<(u64, u32)> = running_ids
            .into_iter()
            .filter_map(|id| RUNNING_VALIDATORS.get(&id).map(|pow| (id, pow)))
            .collect();
        for pid in pending_ids {
            let ppow = PENDING_VALIDATORS.get(&pid).unwrap_or(0);
            if let Some(r) = runnings.iter_mut().find(|x| x.0 == pid) {
                r.1 = ppow;
            } else {
                runnings.push((pid, ppow));
            }
        }
        runnings.retain(|x| x.1 != 0);
        let out: Vec<(u64, SecretNode, u32)> = runnings
            .into_iter()
            .filter_map(|(id, power)| SECRETS.get(&id).map(|node| (id, node, power)))
            .collect();
        Ok(out)
    }

    fn calc_new_validators() {
        // Epoch 切换时重新计算验证者集合：合并 running + pending，剔除权重为 0 的节点
        // Recalculate validator set during epoch transition: merge running + pending, remove nodes with zero weight
        let running_ids = RUNNING_VALIDATOR_IDS.get().unwrap_or_default();
        let pending_ids = PENDING_VALIDATOR_IDS.get().unwrap_or_default();
        let mut runnings: Vec<(u64, u32)> = running_ids
            .into_iter()
            .filter_map(|id| RUNNING_VALIDATORS.get(&id).map(|pow| (id, pow)))
            .collect();
        // 将 pending 中的变更合并到 running：已存在则更新权重，不存在则新增
        // Merge pending changes into running: update weight if exists, add new if not
        for pid in pending_ids.iter() {
            let ppow = PENDING_VALIDATORS.get(&pid).unwrap_or(0);
            if let Some(r) = runnings.iter_mut().find(|x| x.0 == *pid) {
                r.1 = ppow;
            } else {
                runnings.push((*pid, ppow));
            }
        }
        // 过滤掉权重为 0 的节点（被移除的验证者）
        // Filter out nodes with weight 0 (removed validators)
        runnings.retain(|x| x.1 != 0);
        let new_ids: Vec<u64> = runnings.iter().map(|(id, _)| *id).collect();
        for (nid, pow) in runnings.into_iter() {
            RUNNING_VALIDATORS.set(&nid, &pow);
        }
        RUNNING_VALIDATOR_IDS.set(&new_ids);
        // 清理被移除节点的旧权重，避免 secret_update 误判为运行中
        for pid in pending_ids.iter() {
            if PENDING_VALIDATORS.get(pid).unwrap_or(0) == 0 {
                RUNNING_VALIDATORS.clear(pid);
            }
        }
        // 清除已处理的 pending 记录，防止存储膨胀
        for pid in pending_ids.iter() {
            PENDING_VALIDATORS.clear(&pid);
        }
        PENDING_VALIDATOR_IDS.set(&Vec::new());
    }

    /// 添加 TEE 程序版本，返回分配的版本 ID
    #[revive(message, write)]
    pub fn add_code_version(signer: Bytes, signature: Bytes) -> Result<u64, Error> {
        ensure_from_gov()?;
        let id = CODE_VERSIONS.len();
        CODE_VERSIONS
            .insert(&CodeVersion { signer, signature })
            .ok_or(Error::SetCodeFailed)?;
        Ok(id)
    }

    /// 删除指定 TEE 程序版本
    #[revive(message, write)]
    pub fn delete_code_version(id: u64) -> Result<(), Error> {
        ensure_from_gov()?;
        CODE_VERSIONS.clear(&id);
        Ok(())
    }

    /// 查询指定 TEE 程序版本
    #[revive(message)]
    pub fn code_version(id: u64) -> Option<CodeVersion> {
        CODE_VERSIONS.get(&id)
    }

    /// 查询当前版本总数
    #[revive(message)]
    pub fn code_version_len() -> u64 {
        CODE_VERSIONS.len()
    }

    /// 查询所有 TEE 程序版本列表
    #[revive(message)]
    pub fn code_versions(limit: u32) -> Vec<(u64, CodeVersion)> {
        let limit = limit.min(MAX_QUERY_ITEMS);
        CODE_VERSIONS.list(0u64, limit)
    }

    /// Fallback：接收原生代币转账。
    ///
    /// Token 合约向 SUBNET 划转充值协议费用时使用「空 calldata + value」的 subcall
    /// （`api.transfer`）。若本合约没有 `payable` fallback，该调用无法匹配任何消息而直接
    /// revert，导致 Token 侧 recharge / withdraw 以 `TransferFailed` 失败。
    ///
    /// 本函数仅接收原生 value，余额由运行时自动入账；不改状态、不发起外部调用，无重入风险。
    #[revive(fallback, payable)]
    pub fn fallback() {}

    /// SUDO（GOV_CONTRACT）或真实管理员（TEE_CHAIN_MULTI_KEY）均可调用。
    fn ensure_from_gov() -> Result<(), Error> {
        let caller = env().caller();
        let gov = GOV_CONTRACT.get().unwrap_or(Address::zero());
        let tee = TEE_CHAIN_MULTI_KEY.get().unwrap_or(Address::zero());
        ensure!(
            (gov != Address::zero() && caller == gov) || (tee != Address::zero() && caller == tee),
            Error::MustCallByMainContract
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
