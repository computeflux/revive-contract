//! Unit tests for Subnet contract. Uses off_chain Engine (wrevive_api::with_engine).

use super::*;
use wrevive_api::{AccountId, Address, U256, with_engine};

fn gov_caller() -> [u8; 20] {
    [1u8; 20]
}

/// Deploy (new) + init with gov as caller so that subsequent gov-only calls succeed.
fn setup_deployed_and_inited() {
    with_engine(|e| {
        e.reset();
        e.set_caller(gov_caller());
        e.set_call_data(&[]);
    });
    let _ = subnet::new();
    subnet::init().unwrap();
}

#[test]
fn deploy_and_epoch_info() {
    with_engine(|e| {
        e.reset();
        e.set_caller(gov_caller());
        e.set_call_data(&[]);
    });
    let _ = subnet::new();
    let info = subnet::epoch_info();
    assert_eq!(info.epoch, 0);
    assert_eq!(info.epoch_slot, 72000);
    assert_eq!(subnet::tee_chain_key(), Address::zero());
}

#[test]
fn init_sets_gov_and_is_idempotent() {
    with_engine(|e| {
        e.reset();
        e.set_caller(gov_caller());
        e.set_call_data(&[]);
    });
    let _ = subnet::new();
    subnet::init().unwrap();
    assert_eq!(subnet::tee_chain_key(), Address::zero());
    // second init is no-op
    subnet::init().unwrap();
}

#[test]
fn set_epoch_slot_only_by_gov() {
    setup_deployed_and_inited();
    let _ = subnet::set_epoch_slot(36000);
    let info = subnet::epoch_info();
    assert_eq!(info.epoch_slot, 36000);

    with_engine(|e| e.set_caller([99u8; 20]));
    let res = subnet::set_epoch_slot(1);
    assert_eq!(res, Err(Error::MustCallByMainContract));
}

#[test]
fn get_pending_secrets_empty() {
    setup_deployed_and_inited();
    let list = subnet::get_pending_secrets();
    assert!(list.is_empty());
}

// ---------- helpers ----------

fn default_ip() -> Ip {
    Ip {
        ipv4: Some(3232263885),
        ipv6: None,
        domain: None,
    }
}

fn account_id_from_u8(v: u8) -> AccountId {
    AccountId::from([v; 32])
}

/// 48 字节的测试用 BLS 公钥（`secret_register` 要求 bls 非空）
fn bls_key() -> Vec<u8> {
    vec![1u8; 48]
}

// ---------- boot_nodes ----------

#[test]
fn set_boot_nodes_and_boot_nodes() {
    setup_deployed_and_inited();
    let _ = subnet::set_boot_nodes(alloc::vec![2, 0, 1]);
    let nodes = subnet::boot_nodes().unwrap();
    assert!(nodes.is_empty()); // no SECRETS registered yet, so boot_nodes returns empty list
}

// ---------- secret ----------

#[test]
fn secret_register_and_secrets() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"node0".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    assert_eq!(id, 0);

    let list = subnet::secrets(100);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].0, 0);
    assert_eq!(list[0].1.name, b"node0".to_vec());
}

#[test]
fn secret_register_two_then_secrets() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let _ = subnet::secret_register(
        b"n0".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    with_engine(|e| e.set_caller([21u8; 20]));
    let _ = subnet::secret_register(
        b"n1".to_vec(),
        account_id_from_u8(12),
        account_id_from_u8(13),
        default_ip(),
        30120,
        bls_key(),
    )
    .unwrap();
    let list = subnet::secrets(100);
    assert_eq!(list.len(), 2);
}

#[test]
fn secret_update_by_owner() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"old".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    let _ = subnet::secret_update(id, b"new".to_vec(), default_ip(), 30111);
    let list = subnet::secrets(100);
    assert_eq!(list[0].1.name, b"new".to_vec());
    assert_eq!(list[0].1.port, 30111);
}

#[test]
fn secret_deposit_by_owner() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"n".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    let _ = subnet::secret_deposit(id, U256::from(500u64));
    // no direct reader for SECRET_MORTGAGES; secret_delete would fail if deposit != 0
}

// ---------- validator_join / validator_delete ----------

#[test]
fn validator_join_only_by_gov() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"n".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    with_engine(|e| e.set_caller(gov_caller()));
    let _ = subnet::validator_join(id);
    let pending = subnet::get_pending_secrets();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0, id);
    assert_eq!(pending[0].1, 1);
}

#[test]
fn validator_join_non_gov_fails() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"n".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    with_engine(|e| e.set_caller([99u8; 20]));
    let res = subnet::validator_join(id);
    assert_eq!(res, Err(Error::MustCallByMainContract));
}

#[test]
fn validator_join_nonexistent_node_fails() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller(gov_caller()));
    let res = subnet::validator_join(999);
    assert_eq!(res, Err(Error::NodeNotExist));
}

#[test]
fn validator_delete_only_by_gov() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"n".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    with_engine(|e| e.set_caller(gov_caller()));
    let _ = subnet::validator_join(id);
    let _ = subnet::validator_delete(id);
    let pending = subnet::get_pending_secrets();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].1, 0);
}

#[test]
fn first_secret_is_not_validator_until_join() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let _ = subnet::secret_register(
        b"n0".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    // 不再零门槛自动成为验证者
    assert!(subnet::validators().is_empty());
    // 需 gov 显式 join
    with_engine(|e| e.set_caller(gov_caller()));
    subnet::validator_join(0).unwrap();
    let pending = subnet::get_pending_secrets();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0, 0);
    assert_eq!(pending[0].1, 1);
}

#[test]
fn set_next_epoch_before_epoch_slot_returns_epoch_not_expired() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller(gov_caller()));
    // off_chain block_number() returns 0, last_epoch=0, epoch_slot=72000 => (0-0) < 72000
    let res = subnet::set_next_epoch(0);
    assert_eq!(res, Err(Error::EpochNotExpired));
}

// ---------- C-02: SUDO + 侧链双管理员 ----------

#[test]
fn set_next_epoch_captures_side_chain_key() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller(gov_caller()));
    subnet::set_epoch_slot(0).unwrap();
    // 首次成功调用：调用者成为真实管理员（侧链多签）
    with_engine(|e| e.set_caller([9u8; 20]));
    assert!(subnet::set_next_epoch(0).is_ok());
    assert_eq!(subnet::tee_chain_key(), Address::from([9u8; 20]));
    // 其他地址被拒
    with_engine(|e| e.set_caller([8u8; 20]));
    assert_eq!(subnet::set_next_epoch(0), Err(Error::InvalidTeeChainCaller));
    // 侧链多签可继续推进
    with_engine(|e| e.set_caller([9u8; 20]));
    assert!(subnet::set_next_epoch(0).is_ok());
}

#[test]
fn ensure_from_gov_accepts_sudo_and_tee() {
    setup_deployed_and_inited(); // GOV = SUDO, TEE = 0
    with_engine(|e| e.set_caller(gov_caller()));
    assert!(subnet::set_epoch_slot(1).is_ok()); // SUDO
    subnet::set_epoch_slot(0).unwrap();
    with_engine(|e| e.set_caller([9u8; 20]));
    subnet::set_next_epoch(0).unwrap(); // 侧链捕获 TEE
    assert!(subnet::set_epoch_slot(2).is_ok()); // TEE
    with_engine(|e| e.set_caller([8u8; 20]));
    assert_eq!(
        subnet::set_epoch_slot(3),
        Err(Error::MustCallByMainContract)
    );
}

#[test]
fn close_sudo_hands_over_to_tee() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller(gov_caller()));
    subnet::set_epoch_slot(0).unwrap();
    with_engine(|e| e.set_caller([9u8; 20]));
    subnet::set_next_epoch(0).unwrap(); // 建立 TEE
    // SUDO 关闭自己
    with_engine(|e| e.set_caller(gov_caller()));
    assert!(subnet::close_sudo().is_ok());
    assert_eq!(subnet::gov(), Address::zero());
    // SUDO 不再有权限
    assert_eq!(
        subnet::set_epoch_slot(5),
        Err(Error::MustCallByMainContract)
    );
    // TEE 仍可管理
    with_engine(|e| e.set_caller([9u8; 20]));
    assert!(subnet::set_epoch_slot(5).is_ok());
}

#[test]
fn secrets_and_code_versions_are_bounded() {
    setup_deployed_and_inited();
    for i in 0..3u8 {
        with_engine(|e| e.set_caller([20 + i; 20]));
        subnet::secret_register(
            alloc::vec![b'n', i],
            account_id_from_u8(10 + i),
            account_id_from_u8(20 + i),
            default_ip(),
            30000 + i as u32,
            bls_key(),
        )
        .unwrap();
    }
    let list = subnet::secrets(2);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].0, 2);
    assert_eq!(list[1].0, 1);
    assert!(subnet::secrets(0).is_empty());

    with_engine(|e| e.set_caller(gov_caller()));
    subnet::add_code_version(b"s".to_vec(), b"sig".to_vec()).unwrap();
    subnet::add_code_version(b"s2".to_vec(), b"sig2".to_vec()).unwrap();
    assert_eq!(subnet::code_versions(1).len(), 1);
    assert!(subnet::code_versions(0).is_empty());
}

#[test]
fn secret_register_rejects_duplicate_owner() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let _ = subnet::secret_register(
        b"n0".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    let res = subnet::secret_register(
        b"n1".to_vec(),
        account_id_from_u8(12),
        account_id_from_u8(13),
        default_ip(),
        30120,
        bls_key(),
    );
    assert_eq!(res, Err(Error::SecretNodeAlreadyExists));
}

#[test]
fn secret_unmortgage_releases_and_allows_delete() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"n0".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    with_engine(|e| e.value_transferred = U256::from(500u64));
    subnet::secret_deposit(id, U256::from(500u64)).unwrap();
    with_engine(|e| e.value_transferred = U256::ZERO);
    assert_eq!(subnet::secret_mortgage(id), U256::from(500u64));

    subnet::secret_unmortgage(id, U256::from(200u64)).unwrap();
    assert_eq!(subnet::secret_mortgage(id), U256::from(300u64));
    subnet::secret_unmortgage(id, U256::from(300u64)).unwrap();
    assert_eq!(subnet::secret_mortgage(id), U256::ZERO);
    // 抵押归零后可注销
    assert!(subnet::secret_delete(id).is_ok());
    // 已注销节点不可再存入
    with_engine(|e| e.value_transferred = U256::from(100u64));
    assert_eq!(
        subnet::secret_deposit(id, U256::from(100u64)),
        Err(Error::NodeNotExist)
    );
}

#[test]
fn removed_validator_weight_is_cleared() {
    setup_deployed_and_inited();
    with_engine(|e| e.set_caller(gov_caller()));
    subnet::set_epoch_slot(0).unwrap();
    with_engine(|e| e.set_caller([20u8; 20]));
    let id = subnet::secret_register(
        b"n0".to_vec(),
        account_id_from_u8(10),
        account_id_from_u8(11),
        default_ip(),
        30110,
        bls_key(),
    )
    .unwrap();
    with_engine(|e| e.set_caller(gov_caller()));
    subnet::validator_join(id).unwrap();
    subnet::set_next_epoch(0).unwrap();
    assert_eq!(subnet::validators().len(), 1);

    subnet::validator_delete(id).unwrap();
    subnet::set_next_epoch(0).unwrap();
    assert!(subnet::validators().is_empty());
    // 旧权重已清理，owner 可正常改 IP
    with_engine(|e| e.set_caller([20u8; 20]));
    let new_ip = Ip {
        ipv4: Some(1),
        ipv6: None,
        domain: None,
    };
    assert!(subnet::secret_update(id, b"n2".to_vec(), new_ip, 2).is_ok());
}

/// 回归守护：空 calldata 调用（Token 合约 `api.transfer` 划转手续费的形态）
/// 必须被分发器路由到 fallback 并干净返回，而不是走 `return_value(REVERT)`。
/// 若移除 `#[revive(fallback, payable)]`，分发器的 too_short_input 分支会直接 REVERT
/// （在 off_chain 引擎中表现为 panic），本测试随之失败。
#[test]
fn empty_calldata_routes_to_fallback_without_revert() {
    with_engine(|e| {
        e.reset();
        e.set_contract(Address::from([2u8; 20]));
        e.set_caller(gov_caller());
        e.set_call_data(&[]); // 空数据 → input_len < 4 → too_short_input 分支
        e.value_transferred = U256::from(1000u64);
    });
    // 空 calldata 应命中 fallback 并正常返回（不触发 REVERT panic）。
    super::call();
    with_engine(|e| {
        assert!(
            e.return_value.is_none(),
            "empty-calldata call must not revert when a fallback exists"
        );
    });
}
