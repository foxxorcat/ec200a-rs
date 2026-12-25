/* EC200A (ASR1803S, ARMv7-R / PMSAv7 MPU) application link script.
 *
 * Owned by `ec200a-rt`; the application binary crate passes it to the linker
 * from its `build.rs` (`cargo:rustc-link-arg=-T<crates/ec200a-rt/link.ld>`).
 *
 * Image load base is fixed at 0x07330000 (original QuecPython APP RAM budget
 * region, loader hard limit 0x14FFFC -> 0x0747FFFC).  Layout from low to high:
 *
 *   .header  16 B: {entry0_stub|1, entry4_stub|1, entry8_stub|1, 0}  <- OSLO quec_init reads it
 *   .text    Thumb entry stubs (`.text.stubs`), FFI stubs (`.text.oslo_ffi`), Rust code
 *   .rodata  string literals ("rust_main\0", ...)
 *   .data    initialised data (expected empty)
 *   .bss     NOLOAD, not part of `raw`; cleared byte-wise by entry0
 *
 * `raw` = objcopy -O binary = bytes [0x07330000, __bss_start);
 * `raw_len == __bss_start - LOAD_BASE` is checked by tools/check_image.py.
 */
ENTRY(entry0)

LOAD_BASE = 0x07330000;
RAM_END   = 0x0747FFFC;

SECTIONS
{
    . = LOAD_BASE;
    __image_start = .;

    /* ---- 16-byte APP header (written by ec200a-rt's global_asm .header) ---- */
    .header : {
        __header_start = .;
        KEEP(*(.header))
        . = ALIGN(4);
        __header_end = .;
    }
    ASSERT(SIZEOF(.header) == 16, "ec200a-rt: .header must be exactly 16 bytes")

    /* ---- code: entry stubs first, then everything else ---- */
    .text : {
        __text_start = .;
        KEEP(*(.text.stubs))
        *(.text .text.*)
        . = ALIGN(4);
        __text_end = .;
    }

    .rodata : {
        __rodata_start = .;
        *(.rodata .rodata.*)
        /* link anchor: keeps the ec200a-rt runtime object linked (see the app main.rs) */
        . = ALIGN(4);
        KEEP(*(.keep))
        . = ALIGN(4);
        __rodata_end = .;
    }

    .data : {
        __data_start = .;
        *(.data .data.*)
        . = ALIGN(4);
        __data_end = .;
    }

    /* .bss follows .data; NOLOAD, not in raw, cleared by entry0 */
    .bss (NOLOAD) : {
        __bss_start = .;
        *(.bss .bss.* COMMON)
        . = ALIGN(4);
        __bss_end = .;
    }

    /* image budget assertions: everything inside [LOAD_BASE, RAM_END] */
    ASSERT(__header_start == LOAD_BASE, "ec200a-rt: .header must start at LOAD_BASE")
    ASSERT(__header_end == LOAD_BASE + 16, "ec200a-rt: .header must occupy exactly 0x10 bytes")
    ASSERT(__bss_start >= __data_end, "ec200a-rt: .bss overlaps .data")
    ASSERT(__bss_end <= RAM_END, "ec200a-rt: image+bss exceeds RAM budget 0x0747FFFC")

    /* non-loadable sections: keep them out of raw and leave no dangling refs */
    /DISCARD/ : {
        *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*)
        *(.comment) *(.note .note.*) *(.debug .debug.*)
        *(.init_array .fini_array .preinit_array .ctors .dtors)
    }
}
