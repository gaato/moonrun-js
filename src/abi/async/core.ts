import type { AsyncError } from '../../kernel/errors.ts';
import { NULL_HANDLE } from '../../kernel/handles.ts';
import type { Result } from '../../ports/result.ts';
import type { ImportFamily } from '../context.ts';
import { fn } from '../define.ts';
import { LINUX_ERRNO } from '../errno.ts';
import { errnoOf, guest } from './env.ts';

/** Bytes as one char per byte, so path splitting on `/` works on non-UTF-8 paths. */
function latin1(bytes: Uint8Array): string {
  let s = '';
  for (const b of bytes) {
    s += String.fromCharCode(b);
  }
  return s;
}

function fromLatin1(s: string): Uint8Array {
  return Uint8Array.from(s, (c) => c.charCodeAt(0));
}

/** Rust `Path::parent` for an absolute Unix path; `undefined` for `/`. */
export function parentPath(path: string): string | undefined {
  const trimmed = path.replace(/\/+$/, '');
  if (trimmed === '') {
    return undefined;
  }
  const cut = trimmed.lastIndexOf('/');
  if (cut < 0) {
    return '';
  }
  return cut === 0 ? '/' : trimmed.slice(0, cut).replace(/\/+$/, '') || '/';
}

/**
 * `moonbitlang/core` `env/current_exe` and `env/current_exe_dir` (moonrun `core_api`):
 * a NUL-terminated native path in an async c_buffer, or the null handle with
 * `EINVAL` in async's errno when the module did not come from a file.
 */
export const moonbitlangCore: ImportFamily = (ctx) => {
  const kernel = ctx.asyncKernel;
  const pathHandle = (path: Uint8Array | undefined): bigint => {
    if (path === undefined) {
      kernel.errno = LINUX_ERRNO.EINVAL;
      return NULL_HANDLE;
    }
    const buffer = new Uint8Array(path.length + 1);
    buffer.set(path);
    return kernel.cBuffers.insert(buffer);
  };
  const exe = (): Uint8Array | undefined => ctx.host.platform.currentExe;
  // Unlike current_exe, the new core environment imports publish an exact
  // snapshot without a terminator. Only handle-returning imports set errno.
  const snapshot = (result: Result<Uint8Array, AsyncError>): bigint => {
    if (result.ok) return kernel.cBuffers.insert(result.value);
    kernel.errno = errnoOf(result.error);
    return NULL_HANDLE;
  };
  const mutate = (operation: () => Result<void, AsyncError>): number => {
    const result = guest(operation);
    if (!result.ok) return errnoOf(result.error);
    return result.value.ok ? 0 : errnoOf(result.value.error);
  };
  const memory = ctx.memory;
  const windowsTime = () => (memory.bound ? LINUX_ERRNO.ENOTSUP : LINUX_ERRNO.EFAULT);
  return {
    'env/current_dir': fn([], 'u64', () => snapshot(ctx.policy().cwdBytes())),
    'env/get_env_var': fn(['u32', 'u32'], 'u64', (ptr, len) => {
      const key = guest(() => memory.view(ptr, len));
      return snapshot(key.ok ? ctx.policy().envBytes(key.value) : key);
    }),
    'env/set_env_var': fn(['u32', 'u32', 'u32', 'u32'], 'i32', (kp, kl, vp, vl) =>
      mutate(() => ctx.policy().changeEnv(memory.view(kp, kl), memory.view(vp, vl))),
    ),
    'env/unset_env_var': fn(['u32', 'u32'], 'i32', (ptr, len) =>
      mutate(() => ctx.policy().changeEnv(memory.view(ptr, len))),
    ),
    // moonrun registers these symbols on Unix, where the implementation
    // returns ENOTSUP after the registry has acquired the guest memory.
    'time/windows/get_dynamic_time_zone_information': fn(['u32'], 'i32', windowsTime),
    'time/windows/get_time_zone_metadata': fn(['u64', 'u32', 'u32'], 'i32', windowsTime),
    'time/windows/get_current_time_zone_rule': fn(['u64', 'u32'], 'i32', windowsTime),
    'time/windows/get_dynamic_time_zone_information_effective_years': fn(
      ['u64', 'u32'],
      'i32',
      windowsTime,
    ),
    'time/windows/get_time_zone_information_for_year': fn(
      ['u64', 'u32', 'u32'],
      'i32',
      windowsTime,
    ),
    'time/windows/free_time_zone': fn(['u64'], 'i32', () => LINUX_ERRNO.ENOTSUP),
    'env/current_exe': fn([], 'u64', () => pathHandle(exe())),
    'env/current_exe_dir': fn([], 'u64', () => {
      const path = exe();
      const parent = path === undefined ? undefined : parentPath(latin1(path));
      return pathHandle(parent === undefined ? undefined : fromLatin1(parent));
    }),
  };
};
