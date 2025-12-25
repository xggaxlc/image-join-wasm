# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

This is a high-performance image stitching library for WebAssembly that allows stitching multiple canvas tiles into very large images (40000x40000+ pixels) with PNG or JPEG output. The library is written in Rust and compiled to WebAssembly for use in browsers.

## Build Commands

### Building the WASM module
```bash
wasm-pack build --target web --out-dir pkg
```

This compiles the Rust code to WebAssembly and generates JavaScript bindings in the `pkg/` directory.

### Running tests
```bash
# Rust tests
cargo test

# WASM tests (requires wasm-pack)
wasm-pack test --headless --firefox
wasm-pack test --headless --chrome
```

## Architecture

### Core Components

The codebase has three main stitcher implementations in `src/lib.rs`:

1. **ImageStitcher**: For smaller images (< 10000x10000) that fit in memory. Collects all tiles and generates the complete image buffer at once.

2. **PngStreamingStitcher**: For large PNG images (40000x40000+). Uses true streaming - processes tiles row-by-row and immediately encodes pixel rows, only keeping one row of tiles in memory at a time. Uses a continuous zlib stream across all IDAT chunks.

3. **JpegStreamingStitcher**: For large JPEG images. Processes tiles row-by-row but must buffer all RGB data before encoding (JPEG requires the full image for DCT compression). Uses more memory than PNG streaming.

4. **TrueStreamingStitcher**: Deprecated alias for PngStreamingStitcher, kept for backward compatibility.

### Memory Architecture

**Streaming Processing Flow:**
- Tiles are processed in horizontal rows (tile-rows)
- For each tile-row: `add_and_process_tile_row()` accepts tile metadata and pixel data
- Pixel rows covered by the tile-row are immediately encoded
- Tiles that end before the current processing row are discarded from memory
- Only the "active tiles" (covering the current row) are kept in memory

**PNG Streaming:**
- Uses `IdatWriter` that wraps a JavaScript callback
- Writes IDAT chunks incrementally (32KB chunks)
- Uses `ZlibEncoder` to compress scanlines on-the-fly
- Memory usage: ~700MB for 40000x40000 image

**JPEG Streaming:**
- Uses `JpegCallbackWriter` that wraps a JavaScript callback
- Must accumulate all RGB data (width × height × 3 bytes) before encoding
- Converts RGBA to RGB with white background blending
- Memory usage: ~4.8GB for 40000x40000 image

### Tile Coordinate System

- Tiles are positioned using absolute (x, y) coordinates in the final image
- Multiple tiles can overlap; the last added tile wins for overlapping regions
- Tiles can be added in any order, but streaming stitchers process rows sequentially
- For streaming stitchers, tiles should be added row-by-row from top to bottom

### Key Data Structures

- **TileData**: Stores tile position (x, y), dimensions (width, height), and RGBA pixel data
- **IdatWriter**: Custom writer that buffers compressed PNG data and emits IDAT chunks via JavaScript callback
- **JpegCallbackWriter**: Custom writer that buffers JPEG data and streams it via JavaScript callback

## Code Patterns

### WebAssembly Bindings

The codebase uses `wasm-bindgen` to expose Rust structs and functions to JavaScript:
- `#[wasm_bindgen]` attribute on structs and impl blocks exposes them to JS
- JavaScript callbacks are represented as `js_sys::Function`
- Data is passed between JS and Rust using `Vec<u8>` and `js_sys::Uint8Array`

### Error Handling

All public methods return `Result<T, JsValue>` to propagate errors to JavaScript. Rust errors are converted using `.map_err(|e| JsValue::from_str(&format!(...)))`.

### Streaming with Callbacks

The streaming stitchers use JavaScript callbacks to stream output:
1. User provides a callback function: `(chunk: Uint8Array) => void`
2. Rust calls the callback whenever data is ready to be written
3. JavaScript typically writes to a file via File System Access API

## Development Workflow

### Modifying the Rust code

1. Edit `src/lib.rs`
2. Run `wasm-pack build --target web --out-dir pkg`
3. The generated files in `pkg/` are ready to use in the browser

### Testing changes

For testing the library in a browser environment, use the demo files (`index.html`, `index.ts`) that are included in the repository.

### Release builds

The project uses release profile optimizations in `Cargo.toml`:
- `opt-level = "s"`: Optimize for size
- `lto = true`: Link-time optimization for smaller WASM bundles

## Important Constraints

1. **Edition 2024**: The project uses Rust edition 2024 (Cargo.toml line 4)
2. **WASM target**: Code must be compatible with `wasm32-unknown-unknown` target
3. **JavaScript interop**: All public APIs must work across the WASM/JS boundary
4. **Memory limits**: Browser WASM has memory constraints; streaming is essential for large images
5. **No async in WASM exports**: wasm-bindgen doesn't support async functions in exports (use callbacks instead)

## DPI Handling

- **PNG**: DPI is stored via pHYs chunk (pixels per meter = DPI × 39.3701)
- **JPEG**: DPI is set by modifying the JFIF APP0 marker after encoding
  - The `JpegCallbackWriter` intercepts the JPEG stream and modifies bytes 13-17 of the JFIF APP0 segment
  - For non-streaming `ImageStitcher`, the `modify_jpeg_dpi()` function modifies the completed buffer
  - JFIF format: byte 13 = density unit (1=DPI), bytes 14-15 = X density, bytes 16-17 = Y density
