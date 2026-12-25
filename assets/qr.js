// A QR code in byte mode, level M, versions 1 to 6: up to 106 bytes, enough for
// the longest Tailscale name with a port. Returns rows of booleans, or null.
function qrCode(text) {
  const bytes = [...new TextEncoder().encode(text)];
  const version = [16, 28, 44, 64, 86, 108].findIndex(room => bytes.length + 2 <= room) + 1;
  if (!version) return null;
  const [blocks, checks, room] = [[1, 10, 16], [1, 16, 28], [1, 26, 44], [2, 18, 64], [2, 24, 86], [4, 16, 108]][version - 1];
  const half = [4, bytes.length >> 4, bytes.length & 15, ...bytes.flatMap(byte => [byte >> 4, byte & 15]), 0];
  const data = Array.from({length: room}, (_, i) => 2 * i < half.length ? half[2 * i] << 4 | half[2 * i + 1] : (i - bytes.length) % 2 ? 17 : 236);

  const times = (a, b) => { let sum = 0; for (; b; b >>= 1, a = a << 1 ^ (a & 128 ? 285 : 0)) if (b & 1) sum ^= a; return sum; };
  let factors = [1];
  for (let i = 0, root = 1; i < checks; i++, root = times(root, 2)) factors = [...factors, 0].map((factor, at) => factor ^ (at ? times(factors[at - 1], root) : 0));
  const checkOf = block => {
    const rest = [...block, ...Array(checks).fill(0)];
    block.forEach((_, i) => { const lead = rest[i]; factors.forEach((factor, at) => { rest[i + at] ^= times(factor, lead); }); });
    return rest.slice(block.length);
  };
  const parts = Array.from({length: blocks}, (_, i) => data.slice(i * room / blocks, (i + 1) * room / blocks));
  const mixed = columns => columns[0].flatMap((_, i) => columns.map(column => column[i]));
  const stream = [...mixed(parts), ...mixed(parts.map(checkOf))];

  const size = 17 + 4 * version;
  const grid = Array.from({length: size}, () => Array(size).fill(null));
  const square = (row, column, reach, isDark) => {
    for (let y = -reach; y <= reach; y++) for (let x = -reach; x <= reach; x++) {
      if (grid[row + y]?.[column + x] !== undefined) grid[row + y][column + x] = isDark(Math.max(Math.abs(x), Math.abs(y)));
    }
  };
  for (const [row, column] of [[3, 3], [3, size - 4], [size - 4, 3]]) square(row, column, 4, ring => ring !== 2 && ring !== 4);
  if (version > 1) square(size - 7, size - 7, 2, ring => ring !== 1);
  for (let i = 8; i < size - 8; i++) grid[6][i] = grid[i][6] = i % 2 === 0;
  // The format for level M with mask 0 is always the same 15 bits.
  const format = [..."101010000010010"].map(Number);
  format.forEach((bit, i) => {
    const [row, column] = i < 6 ? [8, i] : i < 8 ? [8, i + 1] : i < 9 ? [7, 8] : [14 - i, 8];
    const [otherRow, otherColumn] = i < 7 ? [size - 1 - i, 8] : [8, size - 15 + i];
    grid[row][column] = grid[otherRow][otherColumn] = Boolean(bit);
  });
  grid[size - 8][8] = true;
  let at = 0;
  for (let right = size - 1, isUp = true; right > 0; right -= 2, isUp = !isUp) {
    if (right === 6) right--;
    for (let step = 0; step < size; step++) for (const column of [right, right - 1]) {
      const row = isUp ? size - 1 - step : step;
      if (grid[row][column] !== null) continue;
      const bit = stream[at >> 3] >> (7 - at % 8) & 1;
      at++;
      grid[row][column] = Boolean(bit) !== ((row + column) % 2 === 0);
    }
  }
  return grid;
}

if (typeof module !== "undefined" && module.exports) module.exports = {qrCode};
