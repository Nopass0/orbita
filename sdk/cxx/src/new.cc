/* Replaceable C++ allocation operators for freestanding Orbita programs. */
#include <new>
#include <stdlib.h>

void *operator new(std::size_t size) {
    void *pointer = malloc(size ? size : 1);
    if (pointer == nullptr) abort();
    return pointer;
}

void *operator new[](std::size_t size) { return ::operator new(size); }

void *operator new(std::size_t size, const std::nothrow_t &) noexcept {
    return malloc(size ? size : 1);
}

void *operator new[](std::size_t size, const std::nothrow_t &) noexcept {
    return malloc(size ? size : 1);
}

void operator delete(void *pointer) noexcept { free(pointer); }
void operator delete[](void *pointer) noexcept { free(pointer); }
void operator delete(void *pointer, std::size_t) noexcept { free(pointer); }
void operator delete[](void *pointer, std::size_t) noexcept { free(pointer); }
void operator delete(void *pointer, const std::nothrow_t &) noexcept { free(pointer); }
void operator delete[](void *pointer, const std::nothrow_t &) noexcept { free(pointer); }

/* Abstract-base vtable hooks normally supplied by libstdc++. */
extern "C" void __cxa_pure_virtual() { __builtin_trap(); }
extern "C" void __cxa_deleted_virtual() { __builtin_trap(); }
