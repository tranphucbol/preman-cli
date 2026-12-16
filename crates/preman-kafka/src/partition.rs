//! Where a keyed record goes when the file names no partition: the Java client's
//! `Utils.murmur2` and `toPositive(hash) % partitions`, so preman and a Java producer put the
//! same key on the same partition (record 124).

const SEED: u32 = 0x9747_b28c;
const M: u32 = 0x5bd1_e995;
const R: u32 = 24;
const POSITIVE_MASK: u32 = 0x7fff_ffff;
/// A record without a key goes here; the Java client's sticky choice is not reproducible.
pub const UNKEYED_PARTITION: i32 = 0;

/// Kafka's murmur2, as `org.apache.kafka.common.utils.Utils.murmur2` computes it.
pub fn murmur2(data: &[u8]) -> i32 {
    let length = data.len() as u32;
    let mut h = SEED ^ length;
    let mut chunks = data.chunks_exact(4);
    for chunk in &mut chunks {
        let mut k = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
    }
    let tail = chunks.remainder();
    if tail.len() >= 3 {
        h ^= u32::from(tail[2]) << 16;
    }
    if tail.len() >= 2 {
        h ^= u32::from(tail[1]) << 8;
    }
    if !tail.is_empty() {
        h ^= u32::from(tail[0]);
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h as i32
}

/// The partition the Java client's default partitioner picks for `key` on a topic with
/// `partitions` partitions.
pub fn partition_for_key(key: &[u8], partitions: i32) -> i32 {
    if partitions <= 0 {
        return UNKEYED_PARTITION;
    }
    ((murmur2(key) as u32 & POSITIVE_MASK) % partitions as u32) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hashes and partitions the Java client 3.9.1 printed for these keys on a 6-partition topic.
    const JAVA: [(&str, i32, i32); 9] = [
        ("a", -1_563_381_124, 4),
        ("abc", 479_470_107, 3),
        ("user-42", 1_459_644_460, 4),
        ("tx-000123", 1_334_144_465, 5),
        ("é漢字", -739_521_068, 0),
        ("0", 971_027_396, 2),
        ("hello-world-key", -132_601_508, 0),
        ("k", -1_567_496_736, 2),
        ("123456789", -1_822_237_082, 0),
    ];

    #[test]
    fn given_keys_the_java_client_hashed_when_hashed_then_preman_agrees() {
        for (key, hash, partition) in JAVA {
            assert_eq!(murmur2(key.as_bytes()), hash, "{key}");
            assert_eq!(partition_for_key(key.as_bytes(), 6), partition, "{key}");
        }
    }

    #[test]
    fn given_no_partitions_when_a_key_is_placed_then_it_goes_to_the_unkeyed_partition() {
        assert_eq!(partition_for_key(b"a", 0), UNKEYED_PARTITION);
    }
}
