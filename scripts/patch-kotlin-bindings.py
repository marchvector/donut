#!/usr/bin/env python3
"""Make UniFFI's generated Kotlin async calls safe under any coroutine dispatcher.

uniffiRustCallAsync polls the Rust future again as soon as its continuation resumes. Under an
inline-resuming dispatcher (Dispatchers.Unconfined, Compose's UI-test dispatcher) that resume
happens on the Rust thread that is waking the future, inside the future's own lock, so the next
poll deadlocks: every SSH connect hung at "Connecting…" in the Android UI tests (#29). Polling
on Dispatchers.IO means the resume is always dispatched; the caller still gets the result on its
own context. Run by scripts/build-android.sh after bindgen; fails if the template changed.
"""
import sys

path = sys.argv[1]
src = open(path).read()
old = """    errorHandler: UniffiRustCallStatusErrorHandler<E>
): T {
    try {
        do {"""
new = """    errorHandler: UniffiRustCallStatusErrorHandler<E>
): T = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
    try {
        do {"""
old_ret = """        return liftFunc(
            uniffiRustCallWithError(errorHandler, { status -> completeFunc(rustFuture, status) })
        )"""
new_ret = """        liftFunc(
            uniffiRustCallWithError(errorHandler, { status -> completeFunc(rustFuture, status) })
        )"""
if new in src:
    sys.exit(0)  # already patched
if src.count(old) != 1 or src.count(old_ret) != 1:
    sys.exit(f"{path}: uniffiRustCallAsync isn't the shape scripts/patch-kotlin-bindings.py expects; update the patch")
open(path, "w").write(src.replace(old, new).replace(old_ret, new_ret))
