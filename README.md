# image-join-wasm

High-performance image stitching library for WebAssembly. Stitch multiple canvas tiles into large images (40000x40000+) with PNG or JPEG output.

## Features

- **True streaming** - processes tiles row by row, only keeps one row of tiles in memory
- **Large image support** - handles 40000x40000 pixels and beyond
- **PNG & JPEG output** - with configurable DPI and quality
- **Memory efficient** - streams directly to file via File System Access API
- **TypeScript support** - full type definitions included

## Installation

### Build from source

First, build the WebAssembly module:

```bash
# Install wasm-pack if you haven't already
cargo install wasm-pack

# Build the WASM module
wasm-pack build --target web --out-dir pkg
```

### Using in your project

Copy the generated `pkg/` folder to your project and import directly:

```html
<script type="module">
  import init, { PngStreamingStitcher } from './pkg/image_join_wasm.js';
  await init();
</script>
```

## Usage

### Basic Example - Small Images (< 10000x10000)

For smaller images that fit in memory, use `ImageStitcher`:

```typescript
import init, { ImageStitcher, OutputFormat } from './pkg/image_join_wasm.js';

await init();

// Create stitcher
const stitcher = new ImageStitcher(2000, 1000, 300); // width, height, dpi

// Add tiles from canvas elements
for (const canvas of canvases) {
  const ctx = canvas.getContext('2d');
  const imageData = ctx.getImageData(0, 0, canvas.width, canvas.height);

  stitcher.add_tile_data(
    tileX,           // x position in final image
    tileY,           // y position in final image
    canvas.width,    // tile width
    canvas.height,   // tile height
    new Uint8Array(imageData.data.buffer)  // RGBA data
  );
}

// Generate image
const pngData = stitcher.stitch(OutputFormat.Png, 100);
// or for JPEG:
const jpegData = stitcher.stitch(OutputFormat.Jpeg, 90); // quality 1-100

// Download
const blob = new Blob([pngData], { type: 'image/png' });
const url = URL.createObjectURL(blob);
```

### Streaming Example - Large Images (40000x40000+)

For very large images, use `PngStreamingStitcher` or `JpegStreamingStitcher` with File System Access API:

```typescript
import init, { PngStreamingStitcher, JpegStreamingStitcher } from './pkg/image_join_wasm.js';

await init();

// Ask user where to save
const fileHandle = await window.showSaveFilePicker({
  suggestedName: 'large-image.png',
  types: [{ accept: { 'image/png': ['.png'] } }]
});
const writableStream = await fileHandle.createWritable();

// Create streaming stitcher
const stitcher = new PngStreamingStitcher(40000, 40000, 300);
// Or for JPEG:
// const stitcher = new JpegStreamingStitcher(40000, 40000, 300, 90);

// Callback to write chunks to file
const writeChunk = (chunk: Uint8Array) => {
  writableStream.write(chunk);
};

// Start streaming (writes PNG header)
stitcher.start(writeChunk);

// Process tile rows one at a time
const tileSize = 4096;
const cols = Math.ceil(40000 / tileSize);
const rows = Math.ceil(40000 / tileSize);

for (let tileRow = 0; tileRow < rows; tileRow++) {
  // Prepare tile info for this row
  const tilesInfo = new Uint32Array(cols * 4);
  let totalDataSize = 0;

  for (let col = 0; col < cols; col++) {
    const x = col * tileSize;
    const y = tileRow * tileSize;
    const width = Math.min(tileSize, 40000 - x);
    const height = Math.min(tileSize, 40000 - y);

    tilesInfo[col * 4] = x;
    tilesInfo[col * 4 + 1] = y;
    tilesInfo[col * 4 + 2] = width;
    tilesInfo[col * 4 + 3] = height;
    totalDataSize += width * height * 4;
  }

  // Generate/render tiles for this row
  const pixelData = new Uint8Array(totalDataSize);
  let offset = 0;

  for (let col = 0; col < cols; col++) {
    const canvas = renderTile(col, tileRow); // Your rendering function
    const ctx = canvas.getContext('2d');
    const imageData = ctx.getImageData(0, 0, canvas.width, canvas.height);
    pixelData.set(new Uint8Array(imageData.data.buffer), offset);
    offset += imageData.data.length;
  }

  // Add and process this tile row
  // This immediately encodes the pixel rows and releases memory
  stitcher.add_and_process_tile_row(tilesInfo, pixelData);

  // Check memory usage
  console.log(stitcher.memory_info());
}

// Finish (writes remaining data and IEND chunk)
stitcher.finish(writeChunk);
await writableStream.close();

stitcher.free();
```

### Working with Canvas Elements

```typescript
// Convert canvas to tile data
function canvasToTileData(canvas: HTMLCanvasElement, x: number, y: number) {
  const ctx = canvas.getContext('2d')!;
  const imageData = ctx.getImageData(0, 0, canvas.width, canvas.height);

  return {
    x,
    y,
    width: canvas.width,
    height: canvas.height,
    data: new Uint8Array(imageData.data.buffer)
  };
}

// Example: Stitch a grid of canvas elements
async function stitchCanvasGrid(
  canvases: HTMLCanvasElement[][],  // 2D array [row][col]
  tileWidth: number,
  tileHeight: number
) {
  const rows = canvases.length;
  const cols = canvases[0].length;
  const totalWidth = cols * tileWidth;
  const totalHeight = rows * tileHeight;

  const stitcher = new ImageStitcher(totalWidth, totalHeight, 300);

  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      const canvas = canvases[row][col];
      const ctx = canvas.getContext('2d')!;
      const imageData = ctx.getImageData(0, 0, canvas.width, canvas.height);

      stitcher.add_tile_data(
        col * tileWidth,
        row * tileHeight,
        canvas.width,
        canvas.height,
        new Uint8Array(imageData.data.buffer)
      );
    }
  }

  return stitcher.stitch(OutputFormat.Png, 100);
}
```

## Vite Configuration

If using with Vite, add this to your `vite.config.ts`:

```typescript
import { defineConfig } from 'vite';

export default defineConfig({
  build: {
    target: 'esnext'
  }
});
```

Then use it:

```typescript
// src/imageStitcher.ts
import init, { PngStreamingStitcher } from './pkg/image_join_wasm.js';

let initialized = false;

export async function initWasm() {
  if (!initialized) {
    await init();
    initialized = true;
  }
}

export { PngStreamingStitcher, JpegStreamingStitcher, ImageStitcher, OutputFormat };
```

## API Reference

### ImageStitcher

For smaller images that fit in memory.

```typescript
class ImageStitcher {
  constructor(width: number, height: number, dpi: number);
  add_tile_data(x: number, y: number, width: number, height: number, data: Uint8Array): void;
  stitch(format: OutputFormat, quality: number): Uint8Array;
  tile_count(): number;
  clear(): void;
  free(): void;
}
```

### PngStreamingStitcher

For large PNG images with streaming output.

```typescript
class PngStreamingStitcher {
  constructor(width: number, height: number, dpi: number);
  start(chunkCallback: (chunk: Uint8Array) => void): void;
  add_and_process_tile_row(tilesInfo: Uint32Array, pixelData: Uint8Array): number;
  finish(chunkCallback: (chunk: Uint8Array) => void): void;
  memory_info(): string;
  current_row(): number;
  tile_count(): number;
  free(): void;
}
```

### JpegStreamingStitcher

For large JPEG images. Note: JPEG requires buffering all RGB data before encoding.

```typescript
class JpegStreamingStitcher {
  constructor(width: number, height: number, dpi: number, quality: number);
  start(chunkCallback: (chunk: Uint8Array) => void): void;
  add_and_process_tile_row(tilesInfo: Uint32Array, pixelData: Uint8Array): number;
  finish(chunkCallback: (chunk: Uint8Array) => void): void;
  memory_info(): string;
  current_row(): number;
  tile_count(): number;
  free(): void;
}
```

### OutputFormat

```typescript
enum OutputFormat {
  Png = 0,
  Jpeg = 1
}
```

## Memory Considerations

| Image Size | Tiles (4096px) | PNG Memory | JPEG Memory |
|------------|----------------|------------|-------------|
| 10000x10000 | 9 | ~200 MB | ~300 MB |
| 20000x20000 | 25 | ~400 MB | ~1.2 GB |
| 40000x40000 | 100 | ~700 MB | ~4.8 GB |

**PNG streaming** only keeps one row of tiles in memory at a time.

**JPEG streaming** needs to buffer all RGB data (width × height × 3 bytes) because JPEG encoding requires the full image for DCT compression.

For very large JPEG images (> 20000x20000), consider using PNG instead or splitting into multiple files.

## Browser Support

- Chrome 86+ (File System Access API)
- Edge 86+
- Firefox: Use `StreamSaver.js` polyfill for streaming
- Safari: Limited, use small image mode

## License

MIT
