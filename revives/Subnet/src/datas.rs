//! 子网合约数据类型（SCALE 编码），共享类型来自 primitives。

use parity_scale_codec::{Decode, Encode};
use wrevive_api::{AccountId, Address, BlockNumber, Bytes};

pub use primitives::{Ip, NodeID};

/// TEE 程序版本信息
#[derive(Clone, PartialEq, Eq, Debug, Encode, Decode)]
pub struct CodeVersion {
    pub signer: Bytes,
    pub signature: Bytes,
}

#[derive(Clone, PartialEq, Eq, Debug, Encode, Decode)]
pub struct SecretNode {
    pub name: Bytes,
    pub owner: Address,
    pub validator_id: AccountId,
    pub p2p_id: AccountId,
    pub start_block: BlockNumber,
    pub terminal_block: Option<BlockNumber>,
    pub ip: Ip,
    pub port: u32,
    pub status: u8,
    pub bls: Bytes,
}

#[derive(Clone, PartialEq, Eq, Debug, Encode, Decode)]
pub struct EpochInfo {
    pub epoch: u32,
    pub epoch_slot: u32,
    pub last_epoch_block: BlockNumber,
    pub now: BlockNumber,
    pub tee_chain_pub: Address,
}
