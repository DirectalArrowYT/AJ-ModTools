# Oodle decompression via the game's own Oodle library (not shipped here).
# Set OODLE_LIB to the path of liboodle-data-shared.so (Linux) or oo2core_9_win64.dll.
import ctypes, os
L = ctypes.CDLL(os.environ.get('OODLE_LIB', 'liboodle-data-shared.so'))
f = L.OodleLZ_Decompress
f.restype = ctypes.c_ssize_t
f.argtypes = [ctypes.c_char_p, ctypes.c_ssize_t, ctypes.c_char_p, ctypes.c_ssize_t, ctypes.c_int, ctypes.c_int,
              ctypes.c_int, ctypes.c_void_p, ctypes.c_ssize_t, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p,
              ctypes.c_ssize_t, ctypes.c_int]
def dec(src, n):
    out = ctypes.create_string_buffer(n)
    r = f(src, len(src), out, n, 1, 0, 0, None, 0, None, None, None, 0, 3)
    return out.raw[:r] if r == n else None
