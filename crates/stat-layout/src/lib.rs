//! Test-only component. build.rs extracts the platform-independent pieces
//! of moonrun's file metadata and stat encoder for comparison with TypeScript.
#![allow(dead_code)]

mod filesystem {
    mod os {
        pub(super) mod stat {
            include!(concat!(env!("OUT_DIR"), "/stat_types.rs"));
        }
    }
    mod metadata {
        use super::os;
        include!(concat!(env!("OUT_DIR"), "/kinds.rs"));
    }
    mod job {
        use super::os::stat::{FileKind, StatTimestamp, StatValues};
        use stat::{PackedStat, StatRequest};

        mod stat {
            use super::super::{metadata::file_kind_code, os::stat};
            use stat::StatValues;
            #[derive(Debug)]
            pub(super) enum AsyncHostError { Fault, Inval }
            type AsyncHostResult<T> = Result<T, AsyncHostError>;
            include!(concat!(env!("OUT_DIR"), "/pack.rs"));
        }

        fn kind(code: i64) -> FileKind {
            match code {
                1 => FileKind::Regular,
                2 => FileKind::Directory,
                3 => FileKind::Symlink,
                4 => FileKind::Socket,
                5 => FileKind::Pipe,
                6 => FileKind::BlockDevice,
                7 => FileKind::CharDevice,
                8 => FileKind::Console,
                _ => FileKind::Unknown,
            }
        }

        /// `PackedStat::new(StatRequest::new(mask, capacity)?, values)`. `values` are 12 i64:
        /// kind, size, device, inode, then (seconds, nanoseconds) for access, modify, change,
        /// create; bit i of `present` says whether property i is known. Returns the encoded
        /// length written to `out`, or -1 when the request is invalid.
        ///
        /// # Safety
        /// `values` must point to 12 i64 and `out` to `capacity` bytes.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn stat_pack(mask: u32, capacity: u32, present: u32, values: *const i64, out: *mut u8) -> i32 {
            let Ok(request) = StatRequest::new(mask, capacity) else {
                return -1;
            };
            let v = unsafe { std::slice::from_raw_parts(values, 12) };
            let has = |bit: u32| present & (1 << bit) != 0;
            let time = |bit: u32, i: usize| {
                has(bit).then_some(StatTimestamp { seconds: v[i], nanoseconds: v[i + 1] })
            };
            let packed = PackedStat::new(
                request,
                StatValues {
                    kind: has(0).then(|| kind(v[0])),
                    size: has(1).then_some(v[1]),
                    device_id: has(2).then_some(v[2] as u64),
                    file_id: has(3).then_some(v[3] as u64),
                    access_time: time(4, 4),
                    modify_time: time(5, 6),
                    change_time: time(6, 8),
                    create_time: time(7, 10),
                },
            );
            let bytes = packed.as_bytes();
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
            bytes.len() as i32
        }
    }
}
