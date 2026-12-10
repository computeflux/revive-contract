//! Token 合约 — PolkaVM/wrevive 版本
//! 积分充值/提现合约，从 Solidity Token.sol 迁移。
//!
//! 积分规则 | Point rules:
//!   points = value * RATE / TOKEN_UNIT  (Planck → 积分)
//!   eth    = points * TOKEN_UNIT / RATE  (积分 → Planck)
//!   例: DOT=$4, RATE=4000, TOKEN_UNIT=10^15 → 1 DOT = 4000 积分, 1000 积分 ≈ $1
//!
//! Subnet 合约作为管理员。用户充值直接调用，提现必须由 Subnet 合约调用。
//! 配合 Proxy 合约实现 UUPS 可升级模式。

#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

extern crate alloc;

#[cfg(all(not(test), not(feature = "api")))]
#[global_allocator]
static ALLOC: pvm_bump_allocator::BumpAllocator<65536> = pvm_bump_allocator::BumpAllocator::new();

mod errors;
#[cfg(test)]
mod tests;

use pallet_revive_uapi::CallFlags;
use parity_scale_codec::Encode;
use pvm_contract_sdk::SolType;
use wrevive_api::*;
use wrevive_macro::{mapping, revive_contract, storage};

pub use errors::Error;
pub use primitives::{UniAddr, ensure};

/// Relay 事件记录 | Relay event record
#[derive(Clone, Encode, Decode, Debug)]
pub struct EventRecord {
    pub target_contract: Vec<u8>,
    pub event_type: Vec<u8>,
    pub event_data: Vec<Vec<u8>>,
}

/// ERC20 代币配置 | ERC20 token config
#[derive(Clone, Encode, Decode, Debug, PartialEq, Eq)]
pub struct ERC20TokenConfig {
    pub active: bool,
    pub rate: U256,
    pub unit: U256,
}

/// 提现状态常量 | Withdrawal status constants
pub const WITHDRAWAL_STATUS_PENDING: u8 = 0;
pub const WITHDRAWAL_STATUS_DONE: u8 = 1;
pub const WITHDRAWAL_STATUS_CANCELLED: u8 = 2;

/// 待提现记录 | Pending withdrawal (nonce 唯一标识)
#[derive(Clone, Encode, Decode, Debug, PartialEq, Eq, SolType)]
pub struct PendingWithdrawal {
    pub user: Address,
    pub token: Address, // address(0)=原生币, 其他=ERC20
    pub amount: U256,
    pub status: u8,
}

#[revive_contract]
pub mod token {
    use super::*;
    use crate::{Error, EventRecord, ensure};

    const OWNER: Storage<Address> = storage!(b"owner");
    const SUBNET: Storage<Address> = storage!(b"subnet");

    /// 兑换率: 1 DOT = RATE 积分 | RATE points per 1 DOT
    const RATE: Storage<U256> = storage!(b"rate");
    /// 主链币最小单位 (DOT=10^15 Planck, ETH=10^18 Wei)
    const TOKEN_UNIT: Storage<U256> = storage!(b"token_unit");
    /// ERC20 代币注册表: token_address → config
    const ERC20_TOKENS: Mapping<Address, ERC20TokenConfig> = mapping!(b"erc20_tokens");
    /// ERC20 代币地址列表（用于遍历查询）
    const ERC20_TOKEN_LIST: Storage<Vec<Address>> = storage!(b"erc20_token_list");

    /// Native token 充值开关 (默认开启)
    const NATIVE_ACTIVE: Storage<bool> = storage!(b"native_active");

    /// 充值协议费率 (基点, 10000 = 100%, 默认 500 = 5%)
    const RECHARGE_FEE_RATE: Storage<U256> = storage!(b"recharge_fee_rate");
    /// 提现协议费率 (基点, 10000 = 100%, 默认 500 = 5%)
    const WITHDRAW_FEE_RATE: Storage<U256> = storage!(b"withdraw_fee_rate");

    /// 全局事件 nonce
    const EVENT_NONCE: Storage<u64> = storage!(b"event_nonce");
    /// 事件存储: nonce → EventRecord
    const EVENTS: Mapping<u64, EventRecord> = mapping!(b"events");

    /// 单次查询最多返回的条数（防止无界遍历与 64KB 堆耗尽）
    const MAX_QUERY_ITEMS: u32 = 100;

    /// 待提现记录: nonce → PendingWithdrawal
    const PENDING_WITHDRAWALS: Mapping<u64, PendingWithdrawal> = mapping!(b"pending_wd_v2");
    /// 待提现手续费: nonce → fee（pending 分支记录，claim 时结算）
    const PENDING_FEES: Mapping<u64, U256> = mapping!(b"pending_fees");

    // ========== 构造函数 ==========
    #[revive(constructor)]
    pub fn new() -> Result<(), Error> {
        Ok(())
    }

    // ========== 初始化 ==========
    #[revive(message, write)]
    pub fn init(owner: Option<Address>) -> Result<(), Error> {
        if OWNER.get().is_some() {
            return Ok(());
        }
        let api = env();
        // 部署流程必须保证 deploy+init 原子执行；合约内不设调用者门禁。
        // Deployment must execute deploy+init atomically; no caller gate is enforced here.
        let caller = api.caller();
        let owner_addr = owner.unwrap_or(caller);
        OWNER.set(&owner_addr);
        if RATE.get().is_none() {
            RATE.set(&U256::from(4000u64));
        } // $4/DOT → $1=1000pt
        if TOKEN_UNIT.get().is_none() {
            TOKEN_UNIT.set(&U256::from(1_000_000_000_000_000u64));
        } // DOT: 10^15 Planck
        if EVENT_NONCE.get().is_none() {
            EVENT_NONCE.set(&0u64);
        }
        Ok(())
    }

    // ========== 配置 ==========
    #[revive(message, write)]
    pub fn set_subnet(subnet_addr: Address) -> Result<(), Error> {
        ensure_owner()?;
        ensure!(subnet_addr != Address::zero(), Error::ZeroAddress);
        SUBNET.set(&subnet_addr);
        Ok(())
    }

    /// 转移 Owner（仅当前 Owner）。零地址被拒绝。
    #[revive(message, write)]
    pub fn transfer_owner(new_owner: Address) -> Result<(), Error> {
        ensure_owner()?;
        ensure!(new_owner != Address::zero(), Error::ZeroAddress);
        OWNER.set(&new_owner);
        Ok(())
    }

    /// 查询待提现手续费（按 nonce）。
    #[revive(message)]
    pub fn get_pending_fee(nonce: u64) -> U256 {
        PENDING_FEES.get(&nonce).unwrap_or(U256::ZERO)
    }

    /// 紧急提取合约持有的原生币（仅 owner）。
    #[revive(message, write)]
    pub fn emergency_withdraw() -> Result<(), Error> {
        ensure_owner()?;
        let owner = OWNER.get().unwrap_or(Address::zero());
        let balance = env().balance();
        if balance > U256::ZERO {
            env()
                .transfer(&owner, &balance)
                .map_err(|_| Error::TransferFailed)?;
        }
        Ok(())
    }

    /// 紧急提取合约持有的 ERC20（仅 owner）。
    #[revive(message, write)]
    pub fn emergency_withdraw_erc20(token: Address) -> Result<(), Error> {
        ensure_owner()?;
        let owner = OWNER.get().unwrap_or(Address::zero());
        let calldata = build_balance_of_calldata(&env().address());
        let balance = call_erc20_view(&token, &calldata).unwrap_or(U256::ZERO);
        if balance > U256::ZERO {
            let transfer_calldata = build_transfer_calldata(&owner, balance);
            call_erc20(&token, &transfer_calldata)?;
        }
        Ok(())
    }

    #[revive(message, write)]
    pub fn set_rate(new_rate: U256) -> Result<(), Error> {
        ensure_owner()?;
        ensure!(
            new_rate > U256::from(0u64),
            Error::AmountMustBeGreaterThanZero
        );
        RATE.set(&new_rate);
        Ok(())
    }

    #[revive(message, write)]
    pub fn set_token_unit(unit: U256) -> Result<(), Error> {
        ensure_owner()?;
        ensure!(unit > U256::from(0u64), Error::AmountMustBeGreaterThanZero);
        TOKEN_UNIT.set(&unit);
        Ok(())
    }

    /// 启用/禁用 Native token 充值
    #[revive(message, write)]
    pub fn set_native_active(active: bool) -> Result<(), Error> {
        ensure_owner()?;
        NATIVE_ACTIVE.set(&active);
        Ok(())
    }

    /// 设置充值协议费率 (基点, 10000 = 100%)，仅 SUBNET 可设置
    #[revive(message, write)]
    pub fn set_recharge_fee_rate(rate: U256) -> Result<(), Error> {
        ensure_subnet()?;
        ensure!(rate < U256::from(10_000u64), Error::FeeRateTooHigh);
        RECHARGE_FEE_RATE.set(&rate);
        Ok(())
    }

    /// 设置提现协议费率 (基点, 10000 = 100%)，仅 SUBNET 可设置
    #[revive(message, write)]
    pub fn set_withdraw_fee_rate(rate: U256) -> Result<(), Error> {
        ensure_subnet()?;
        ensure!(rate < U256::from(10_000u64), Error::FeeRateTooHigh);
        WITHDRAW_FEE_RATE.set(&rate);
        Ok(())
    }

    // ========== ERC20 管理 ==========

    /// 注册/更新 ERC20 代币 | Register / update ERC20 token
    #[revive(message, write)]
    pub fn set_erc20_token(
        token: Address,
        active: bool,
        rate: U256,
        unit: U256,
    ) -> Result<(), Error> {
        ensure_owner()?;
        ensure!(token != Address::zero(), Error::ZeroAddress);
        ensure!(rate > U256::from(0u64), Error::AmountMustBeGreaterThanZero);
        ensure!(unit > U256::from(0u64), Error::AmountMustBeGreaterThanZero);

        // 新代币加入列表
        if ERC20_TOKENS.get(&token).is_none() {
            let mut list = ERC20_TOKEN_LIST.get().unwrap_or_default();
            list.push(token);
            ERC20_TOKEN_LIST.set(&list);
        }

        ERC20_TOKENS.set(&token, &ERC20TokenConfig { active, rate, unit });
        Ok(())
    }

    // ========== 充值/提现 (SCALE) ==========
    #[revive(message, write, payable)]
    pub fn recharge() -> Result<U256, Error> {
        recharge_impl()
    }

    #[revive(message, write)]
    pub fn withdraw(user: Address, points: U256, nonce: u64) -> Result<(), Error> {
        withdraw_impl(user, points, nonce)
    }

    #[revive(message, write)]
    pub fn withdraw_erc20(
        token: Address,
        user: Address,
        points: U256,
        nonce: u64,
    ) -> Result<(), Error> {
        withdraw_erc20_impl(token, user, points, nonce)
    }

    // ========== 充值/提现 (Sol ABI) ==========
    #[revive(
        message,
        write,
        payable,
        sol,
        selector = "0x4cddae28",
        name = "recharge"
    )]
    pub fn recharge_sol() -> Result<U256, Error> {
        recharge_impl()
    }

    #[revive(message, write, sol, selector = "0x8dd808fa", name = "rechargeErc20")]
    pub fn recharge_erc20(token: Address, amount: U256) -> Result<U256, Error> {
        recharge_erc20_impl(token, amount)
    }

    #[revive(message, write)]
    pub fn recharge_erc20_codec(token: Address, amount: U256) -> Result<U256, Error> {
        recharge_erc20_impl(token, amount)
    }

    // ========== Relay 查询 ==========
    #[revive(message)]
    pub fn get_latest_nonce() -> u64 {
        EVENT_NONCE.get().unwrap_or(0u64)
    }

    #[revive(message)]
    pub fn get_events(from: u64, to: u64, limit: u32) -> Vec<EventRecord> {
        let limit = limit.min(MAX_QUERY_ITEMS) as u64;
        if limit == 0 {
            return Vec::new();
        }
        let nonce = EVENT_NONCE.get().unwrap_or(0u64);
        // `to == 0` 表示查到最新；先 clamp 到当前 nonce，再按 limit 截断
        let end = if to == 0 { nonce } else { to.min(nonce) };
        if from > end {
            return Vec::new();
        }
        let end = end.min(from.saturating_add(limit - 1));
        let mut events = Vec::with_capacity((end - from + 1) as usize);
        for n in from..=end {
            if let Some(ev) = EVENTS.get(&n) {
                events.push(ev);
            }
        }
        events
    }

    #[revive(message)]
    pub fn get_event(nonce: u64) -> Option<EventRecord> {
        EVENTS.get(&nonce)
    }

    // ========== 查询 (SCALE) ==========

    /// DOT → 积分换算 (只读) | DOT → points conversion (read-only)
    #[revive(message)]
    pub fn to_points(dot_amount: U256) -> U256 {
        let rate = RATE.get().unwrap_or(U256::from(4000u64));
        let token_unit = TOKEN_UNIT
            .get()
            .unwrap_or(U256::from(1_000_000_000_000_000u64));
        dot_amount * rate / token_unit
    }

    #[revive(message)]
    pub fn get_rate() -> U256 {
        RATE.get().unwrap_or(U256::from(4000u64))
    }

    #[revive(message)]
    pub fn get_token_unit() -> U256 {
        TOKEN_UNIT
            .get()
            .unwrap_or(U256::from(1_000_000_000_000_000u64))
    }

    /// Native token 充值是否启用
    #[revive(message)]
    pub fn get_native_active() -> bool {
        NATIVE_ACTIVE.get().unwrap_or(true) // 默认开启
    }

    /// 充值协议费率 (基点, 10000 = 100%, 默认 500 = 5%)
    #[revive(message)]
    pub fn get_recharge_fee_rate() -> U256 {
        RECHARGE_FEE_RATE.get().unwrap_or(U256::from(500u64))
    }

    /// 提现协议费率 (基点, 10000 = 100%, 默认 500 = 5%)
    #[revive(message)]
    pub fn get_withdraw_fee_rate() -> U256 {
        WITHDRAW_FEE_RATE.get().unwrap_or(U256::from(500u64))
    }

    #[revive(message)]
    pub fn get_subnet() -> Address {
        SUBNET.get().unwrap_or(Address::zero())
    }

    #[revive(message)]
    pub fn owner() -> Address {
        OWNER.get().unwrap_or(Address::zero())
    }

    // ========== 查询 (Sol ABI) ==========

    #[revive(message, sol, selector = "0xc718a401", name = "toPoints")]
    pub fn to_points_sol(dot_amount: U256) -> U256 {
        let rate = RATE.get().unwrap_or(U256::from(4000u64));
        let token_unit = TOKEN_UNIT
            .get()
            .unwrap_or(U256::from(1_000_000_000_000_000u64));
        dot_amount * rate / token_unit
    }

    #[revive(message, sol, selector = "0x679aefce", name = "getRate")]
    pub fn get_rate_sol() -> U256 {
        RATE.get().unwrap_or(U256::from(4000u64))
    }

    #[revive(message, sol, selector = "0x8da5cb5b", name = "owner")]
    pub fn owner_sol() -> Address {
        OWNER.get().unwrap_or(Address::zero())
    }

    /// Native token 充值是否启用 (Sol ABI)
    #[revive(message, sol, selector = "0xe3d1ddbe", name = "getNativeActive")]
    pub fn get_native_active_sol() -> bool {
        NATIVE_ACTIVE.get().unwrap_or(true) // 默认开启
    }

    /// 充值协议费率 (Sol ABI, 基点)
    #[revive(message, sol, selector = "0x62df0d95", name = "getRechargeFeeRate")]
    pub fn get_recharge_fee_rate_sol() -> U256 {
        RECHARGE_FEE_RATE.get().unwrap_or(U256::from(500u64))
    }

    /// 提现协议费率 (Sol ABI, 基点)
    #[revive(message, sol, selector = "0x84719695", name = "getWithdrawFeeRate")]
    pub fn get_withdraw_fee_rate_sol() -> U256 {
        WITHDRAW_FEE_RATE.get().unwrap_or(U256::from(500u64))
    }

    // ========== ERC20 查询 ==========
    #[revive(message)]
    pub fn get_erc20_config(token: Address) -> (bool, U256, U256) {
        match ERC20_TOKENS.get(&token) {
            Some(c) => (c.active, c.rate, c.unit),
            None => (false, U256::from(0u64), U256::from(0u64)),
        }
    }

    #[revive(message)]
    pub fn get_erc20_count() -> u64 {
        let list = ERC20_TOKEN_LIST.get().unwrap_or_default();
        list.len() as u64
    }

    /// 返回 ERC20 代币列表 | Return ERC20 token list
    #[revive(message)]
    pub fn get_erc20_list() -> Vec<(Address, bool, U256, U256)> {
        let list = ERC20_TOKEN_LIST.get().unwrap_or_default();
        let mut result = Vec::with_capacity(list.len());
        for addr in &list {
            if let Some(c) = ERC20_TOKENS.get(addr) {
                result.push((*addr, c.active, c.rate, c.unit));
            }
        }
        result
    }

    // ========== ERC20 查询 sol ==========
    #[revive(message, sol, selector = "0xab2ea17c", name = "getERC20Config")]
    pub fn get_erc20_config_sol(token: Address) -> (bool, U256, U256) {
        match ERC20_TOKENS.get(&token) {
            Some(c) => (c.active, c.rate, c.unit),
            None => (false, U256::from(0u64), U256::from(0u64)),
        }
    }

    /// 查询合约持有的 ERC20 代币余额 | Query ERC20 token balance held by this contract
    #[revive(message)]
    pub fn get_erc20_balance(token: Address) -> U256 {
        let contract_addr = env().address();
        let calldata = build_balance_of_calldata(&contract_addr);
        call_erc20_view(&token, &calldata).unwrap_or(U256::from(0u64))
    }

    /// 已注册 ERC20 代币数量 (Sol ABI)
    #[revive(message, sol, selector = "0xd904d11e", name = "getERC20Count")]
    pub fn get_erc20_count_sol() -> U256 {
        let list = ERC20_TOKEN_LIST.get().unwrap_or_default();
        U256::from(list.len() as u64)
    }

    /// 返回 ERC20 代币列表 | Return ERC20 token list
    #[revive(message, sol, selector = "0x6657df03", name = "getERC20List")]
    pub fn get_erc20_list_sol() -> Vec<(Address, bool, U256, U256)> {
        let list = ERC20_TOKEN_LIST.get().unwrap_or_default();
        let mut result = Vec::with_capacity(list.len());
        for addr in &list {
            if let Some(c) = ERC20_TOKENS.get(addr) {
                result.push((*addr, c.active, c.rate, c.unit));
            }
        }
        result
    }

    /// 查询待提现记录（按 nonce）
    /// 返回的 PendingWithdrawal 中 user 为 address(0) 表示该 nonce 不存在
    #[revive(message, sol, selector = "0x946f508a", name = "getPendingWithdrawal")]
    pub fn get_pending_withdrawal_sol(nonce: u64) -> PendingWithdrawal {
        PENDING_WITHDRAWALS
            .get(&nonce)
            .unwrap_or(PendingWithdrawal {
                user: Address::zero(),
                token: Address::zero(),
                amount: U256::from(0u64),
                status: WITHDRAWAL_STATUS_PENDING,
            })
    }

    /// 用户领取待提现资金（按 nonce）
    #[revive(message, write, sol, selector = "0x71af55ee", name = "claimWithdrawal")]
    pub fn claim_withdrawal_sol(nonce: u64) -> Result<(), Error> {
        let caller = env().caller();
        let mut pending = PENDING_WITHDRAWALS
            .get(&nonce)
            .ok_or(Error::InsufficientBalance)?;

        if pending.user != caller {
            return Err(Error::OnlyOwner);
        }

        if pending.status != WITHDRAWAL_STATUS_PENDING {
            return Err(Error::InsufficientBalance);
        }

        pending.status = WITHDRAWAL_STATUS_DONE;
        PENDING_WITHDRAWALS.set(&nonce, &pending);

        let fee = PENDING_FEES.get(&nonce).unwrap_or(U256::ZERO);
        let total = pending.amount + fee;
        if pending.token == Address::zero() {
            if env().balance() < total {
                return Err(Error::InsufficientBalance);
            }
            if fee > U256::ZERO {
                let subnet = SUBNET.get().unwrap_or(Address::zero());
                ensure!(subnet != Address::zero(), Error::ZeroAddress);
                env()
                    .transfer(&subnet, &fee)
                    .map_err(|_| Error::TransferFailed)?;
            }
            env()
                .transfer(&caller, &pending.amount)
                .map_err(|_| Error::TransferFailed)?;
        } else {
            let balance_calldata = build_balance_of_calldata(&env().address());
            let contract_balance =
                call_erc20_view(&pending.token, &balance_calldata).unwrap_or(U256::ZERO);
            if contract_balance < total {
                return Err(Error::InsufficientBalance);
            }
            if fee > U256::ZERO {
                let subnet = SUBNET.get().unwrap_or(Address::zero());
                ensure!(subnet != Address::zero(), Error::ZeroAddress);
                let fee_calldata = build_transfer_calldata(&subnet, fee);
                call_erc20(&pending.token, &fee_calldata)?;
            }
            let calldata = build_transfer_calldata(&caller, pending.amount);
            call_erc20(&pending.token, &calldata)?;
        }
        PENDING_FEES.clear(&nonce);

        // 通知 teechain 提现完成
        let mut args = Vec::new();
        args.push(Encode::encode(&nonce));
        emit_event(b"gateway", b"WithdrawalDone", args);
        Ok(())
    }

    /// 用户取消待提现（按 nonce）
    #[revive(
        message,
        write,
        sol,
        selector = "0x2bd34cc9",
        name = "cancelWithdrawal"
    )]
    pub fn cancel_withdrawal_sol(nonce: u64) -> Result<(), Error> {
        let caller = env().caller();
        let mut pending = PENDING_WITHDRAWALS
            .get(&nonce)
            .ok_or(Error::InsufficientBalance)?;

        if pending.user != caller {
            return Err(Error::OnlyOwner);
        }

        if pending.status != WITHDRAWAL_STATUS_PENDING {
            return Err(Error::InsufficientBalance);
        }

        pending.status = WITHDRAWAL_STATUS_CANCELLED;
        PENDING_WITHDRAWALS.set(&nonce, &pending);

        // 通知 teechain 提现已取消
        let mut args = Vec::new();
        args.push(Encode::encode(&nonce));
        emit_event(b"gateway", b"WithdrawalCancelled", args);
        Ok(())
    }

    // ========== 默认充值（fallback） ==========
    #[revive(fallback, payable)]
    pub fn fallback() {
        let api = env();
        let value = api.value_transferred();
        if value > U256::from(0u64) {
            // 检查 Native token 充值是否启用
            if !NATIVE_ACTIVE.get().unwrap_or(true) {
                api.return_value(ReturnFlags::REVERT, &[]);
            }
            // 收取协议费用，转到 SUBNET 地址
            let fee = value * get_recharge_fee_rate() / U256::from(10_000u64);
            let net_value = value - fee;
            if fee > U256::from(0u64) {
                let subnet = SUBNET.get().unwrap_or(Address::zero());
                if subnet != Address::zero() {
                    let _ = api.transfer(&subnet, &fee);
                }
            }
            let points = value_to_points(net_value);
            if points == U256::from(0u64) {
                api.return_value(ReturnFlags::REVERT, &[]);
            }
            let caller = api.caller();

            // 积分由 TEE 子链管理，合约只发事件
            let mut args = Vec::new();
            args.push(Encode::encode(&UniAddr {
                t: 2,
                v: caller.as_ref().to_vec(),
            }));
            args.push(Encode::encode(&points));
            emit_event(b"gateway", b"Recharge", args);
        }
    }

    // ========== 内部实现 ==========
    fn recharge_impl() -> Result<U256, Error> {
        ensure_native_active()?;
        let api = env();
        let value = api.value_transferred();
        ensure!(value > U256::from(0u64), Error::AmountMustBeGreaterThanZero);

        // 收取协议费用，转到 SUBNET 地址
        let fee = value * get_recharge_fee_rate() / U256::from(10_000u64);
        let net_value = value - fee;
        if fee > U256::from(0u64) {
            let subnet = SUBNET.get().unwrap_or(Address::zero());
            ensure!(subnet != Address::zero(), Error::ZeroAddress);
            api.transfer(&subnet, &fee)
                .map_err(|_| Error::TransferFailed)?;
        }

        let points = value_to_points(net_value);
        ensure!(
            points > U256::from(0u64),
            Error::AmountMustBeGreaterThanZero
        );

        let caller = api.caller();
        // 积分由 TEE 子链管理，合约只发事件
        let mut args = Vec::new();
        args.push(Encode::encode(&UniAddr {
            t: 2,
            v: caller.as_ref().to_vec(),
        }));
        args.push(Encode::encode(&points));
        emit_event(b"gateway", b"Recharge", args);
        Ok(points)
    }

    fn withdraw_impl(user: Address, points: U256, nonce: u64) -> Result<(), Error> {
        ensure_subnet()?;
        ensure!(
            points > U256::from(0u64),
            Error::AmountMustBeGreaterThanZero
        );

        // 如果 nonce 已存在，说明侧链重复提交，直接返回 Ok
        if PENDING_WITHDRAWALS.get(&nonce).is_some() {
            return Ok(());
        }

        // 积分余额由 TEE 子链校验，合约记录待提现
        let native_amount = points_to_value(points);
        ensure!(
            native_amount > U256::from(0u64),
            Error::AmountMustBeGreaterThanZero
        );

        // 收取协议费用，转到 SUBNET 地址，用户收到净额
        let fee = native_amount * get_withdraw_fee_rate() / U256::from(10_000u64);
        let net_amount = native_amount - fee;

        // 余额充足则直接转账，无需用户后续 claim
        if env().balance() >= native_amount {
            if fee > U256::from(0u64) {
                let subnet = SUBNET.get().unwrap_or(Address::zero());
                ensure!(subnet != Address::zero(), Error::ZeroAddress);
                env()
                    .transfer(&subnet, &fee)
                    .map_err(|_| Error::TransferFailed)?;
            }
            env()
                .transfer(&user, &net_amount)
                .map_err(|_| Error::TransferFailed)?;

            PENDING_WITHDRAWALS.set(
                &nonce,
                &PendingWithdrawal {
                    user,
                    token: Address::zero(),
                    amount: net_amount,
                    status: WITHDRAWAL_STATUS_DONE,
                },
            );

            let mut args = Vec::new();
            args.push(Encode::encode(&nonce));
            emit_event(b"gateway", b"WithdrawalDone", args);
            return Ok(());
        }

        // 余额不足，记录待提现，用户后续自行 claim
        PENDING_WITHDRAWALS.set(
            &nonce,
            &PendingWithdrawal {
                user,
                token: Address::zero(),
                amount: net_amount,
                status: WITHDRAWAL_STATUS_PENDING,
            },
        );
        PENDING_FEES.set(&nonce, &fee);
        Ok(())
    }

    // ========== ERC20 内部实现 ==========
    fn recharge_erc20_impl(token: Address, amount: U256) -> Result<U256, Error> {
        let config = ensure_erc20_active(&token)?;
        ensure!(
            amount > U256::from(0u64),
            Error::AmountMustBeGreaterThanZero
        );

        let caller = env().caller();
        let contract_addr = env().address();

        // 调用 ERC20.transferFrom(caller, self, amount)
        let calldata = build_transfer_from_calldata(&caller, &contract_addr, amount);
        let _ = call_erc20(&token, &calldata).map_err(|_| Error::ERC20TransferFailed)?;

        // 收取协议费用，转到 SUBNET 地址
        let fee = amount * get_recharge_fee_rate() / U256::from(10_000u64);
        let net_amount = amount - fee;
        if fee > U256::from(0u64) {
            let subnet = SUBNET.get().unwrap_or(Address::zero());
            ensure!(subnet != Address::zero(), Error::ZeroAddress);
            let fee_calldata = build_transfer_calldata(&subnet, fee);
            call_erc20(&token, &fee_calldata).map_err(|_| Error::ERC20TransferFailed)?;
        }

        // 换算积分: points = net_amount * rate / unit
        let points = net_amount * config.rate / config.unit;
        ensure!(
            points >= U256::from(1_999_000u64),
            Error::PointsBelowMinimum
        );

        // 积分由 TEE 子链管理，合约只发事件
        let mut args = Vec::new();
        args.push(Encode::encode(&UniAddr {
            t: 2,
            v: caller.as_ref().to_vec(),
        }));
        args.push(Encode::encode(&points));
        emit_event(b"gateway", b"Recharge", args);
        Ok(points)
    }

    fn withdraw_erc20_impl(
        token: Address,
        user: Address,
        points: U256,
        nonce: u64,
    ) -> Result<(), Error> {
        ensure_subnet()?;
        let config = ensure_erc20_active(&token)?;
        ensure!(
            points > U256::from(0u64),
            Error::AmountMustBeGreaterThanZero
        );

        // 如果 nonce 已存在，说明侧链重复提交，直接返回 Ok
        if PENDING_WITHDRAWALS.get(&nonce).is_some() {
            return Ok(());
        }

        // 换算 ERC20 数量: amount = points * unit / rate
        let amount = points * config.unit / config.rate;
        ensure!(
            amount > U256::from(0u64),
            Error::AmountMustBeGreaterThanZero
        );

        // 收取协议费用，转到 SUBNET 地址，用户收到净额
        let fee = amount * get_withdraw_fee_rate() / U256::from(10_000u64);
        let net_amount = amount - fee;

        // 查询合约持有的 ERC20 余额
        let balance_calldata = build_balance_of_calldata(&env().address());
        let contract_balance =
            call_erc20_view(&token, &balance_calldata).unwrap_or(U256::from(0u64));

        // 余额充足则直接转账，无需用户后续 claim
        if contract_balance >= amount {
            if fee > U256::from(0u64) {
                let subnet = SUBNET.get().unwrap_or(Address::zero());
                ensure!(subnet != Address::zero(), Error::ZeroAddress);
                let fee_calldata = build_transfer_calldata(&subnet, fee);
                call_erc20(&token, &fee_calldata).map_err(|_| Error::ERC20TransferFailed)?;
            }
            let transfer_calldata = build_transfer_calldata(&user, net_amount);
            call_erc20(&token, &transfer_calldata)?;

            PENDING_WITHDRAWALS.set(
                &nonce,
                &PendingWithdrawal {
                    user,
                    token,
                    amount: net_amount,
                    status: WITHDRAWAL_STATUS_DONE,
                },
            );

            let mut args = Vec::new();
            args.push(Encode::encode(&nonce));
            emit_event(b"gateway", b"WithdrawalDone", args);
            return Ok(());
        }

        // 余额不足，记录待提现，用户后续自行 claim
        PENDING_WITHDRAWALS.set(
            &nonce,
            &PendingWithdrawal {
                user,
                token,
                amount: net_amount,
                status: WITHDRAWAL_STATUS_PENDING,
            },
        );
        PENDING_FEES.set(&nonce, &fee);
        Ok(())
    }

    // ========== 积分换算 ==========
    /// Planck → 积分: value * RATE / TOKEN_UNIT
    fn value_to_points(value: U256) -> U256 {
        let rate = RATE.get().unwrap_or(U256::from(4000u64));
        let unit = TOKEN_UNIT
            .get()
            .unwrap_or(U256::from(1_000_000_000_000_000u64));
        value * rate / unit
    }

    /// 积分 → Planck: points * TOKEN_UNIT / RATE
    fn points_to_value(points: U256) -> U256 {
        let rate = RATE.get().unwrap_or(U256::from(4000u64));
        let unit = TOKEN_UNIT
            .get()
            .unwrap_or(U256::from(1_000_000_000_000_000u64));
        points * unit / rate
    }

    // ========== Relay 内部 ==========
    fn emit_event(target_contract: &[u8], event_type: &[u8], event_data: Vec<Vec<u8>>) {
        let nonce = EVENT_NONCE.get().unwrap_or(0u64) + 1;
        EVENT_NONCE.set(&nonce);
        EVENTS.set(
            &nonce,
            &EventRecord {
                target_contract: target_contract.to_vec(),
                event_type: event_type.to_vec(),
                event_data,
            },
        );
    }

    // ========== 内部辅助 ==========
    fn ensure_subnet() -> Result<(), Error> {
        let caller = env().caller();
        let subnet = SUBNET.get().unwrap_or(Address::zero());
        ensure!(caller == subnet, Error::OnlySubnet);
        Ok(())
    }

    fn ensure_owner() -> Result<(), Error> {
        let caller = env().caller();
        let owner = OWNER.get().unwrap_or(Address::zero());
        ensure!(caller == owner, Error::OnlyOwner);
        Ok(())
    }

    fn ensure_native_active() -> Result<(), Error> {
        let active = NATIVE_ACTIVE.get().unwrap_or(true);
        ensure!(active, Error::NativeDisabled);
        Ok(())
    }

    /// 校验 ERC20 已注册且激活 | Ensure ERC20 token registered and active
    fn ensure_erc20_active(token: &Address) -> Result<ERC20TokenConfig, Error> {
        let config = ERC20_TOKENS.get(token).ok_or(Error::ERC20NotSupported)?;
        if !config.active {
            return Err(Error::ERC20Inactive);
        }
        Ok(config)
    }

    /// 调用 ERC20 合约 | Call ERC20 contract
    fn call_erc20(contract: &Address, calldata: &[u8]) -> Result<(), Error> {
        let api = env();
        // 用 call 而非 call_evm（与 Proxy 合约保持一致，兼容性更好）
        api.call(
            CallFlags::empty(),
            contract,
            u64::MAX,          // ref_time_limit
            u64::MAX,          // proof_size_limit
            &U256::from(0u64), // deposit
            &U256::from(0u64), // value
            calldata,
            None,
        )
        .map_err(|_| Error::ERC20TransferFailed)?;

        // 解析 bool 返回值: ERC20 transfer 返回 uint256(bool)，大端，最后一字节为 0/1
        let len = api.return_data_size() as usize;
        if len == 0 {
            // 部分 ERC20 成功时不返回数据；视为成功
            return Ok(());
        }
        if len < 32 {
            return Err(Error::ERC20TransferFailed);
        }
        let mut buf = [0u8; 32];
        let mut out = &mut buf[..];
        api.return_data_copy(&mut out, 0);
        if buf[31] != 0 {
            Ok(())
        } else {
            Err(Error::ERC20TransferFailed)
        }
    }

    /// 构造 transfer(address,uint256) calldata
    fn build_transfer_calldata(to: &Address, amount: U256) -> Vec<u8> {
        let mut data = Vec::with_capacity(4 + 32 + 32);
        data.extend_from_slice(&[0xa9, 0x05, 0x9c, 0xbb]); // selector: transfer(address,uint256)
        data.extend_from_slice(&[0u8; 12]); // pay to
        data.extend_from_slice(to.as_ref());
        data.extend_from_slice(&amount.to_be_bytes()); // pay amount
        data
    }

    /// 构造 transferFrom(address,address,uint256) calldata
    fn build_transfer_from_calldata(from: &Address, to: &Address, amount: U256) -> Vec<u8> {
        let mut data = Vec::with_capacity(4 + 32 * 3);
        data.extend_from_slice(&[0x23, 0xb8, 0x72, 0xdd]); // selector: transferFrom(address,address,uint256)
        data.extend_from_slice(&[0u8; 12]); // pay from
        data.extend_from_slice(from.as_ref());
        data.extend_from_slice(&[0u8; 12]); // pay to
        data.extend_from_slice(to.as_ref());
        data.extend_from_slice(&amount.to_be_bytes()); // pay amount
        data
    }

    /// 构造 balanceOf(address) calldata
    fn build_balance_of_calldata(account: &Address) -> Vec<u8> {
        let mut data = Vec::with_capacity(4 + 32);
        data.extend_from_slice(&[0x70, 0xa0, 0x82, 0x31]); // selector: balanceOf(address)
        data.extend_from_slice(&[0u8; 12]); // address
        data.extend_from_slice(account.as_ref());
        data
    }

    /// 调用 ERC20 view 函数，返回 U256 结果
    fn call_erc20_view(contract: &Address, calldata: &[u8]) -> Result<U256, Error> {
        let api = env();
        api.call(
            CallFlags::empty(),
            contract,
            u64::MAX,
            u64::MAX,
            &U256::from(0u64),
            &U256::from(0u64),
            calldata,
            None,
        )
        .map_err(|_| Error::ERC20TransferFailed)?;
        let len = api.return_data_size() as usize;
        if len < 32 {
            return Err(Error::ERC20TransferFailed);
        }
        let mut buf = [0u8; 32];
        let mut out = &mut buf[..];
        api.return_data_copy(&mut out, 0);
        Ok(U256::from_be_bytes(buf))
    }
}
