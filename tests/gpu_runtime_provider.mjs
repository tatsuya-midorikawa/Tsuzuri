// A WebGPU provider that needs no adapter, for tests/gpu_runtime.mjs (F09 Phase 2 review fixes): the kernel of `init_main`
// writes the number of each lane (an identity kernel), so the WASM host (src/runtime/webgpu.mjs) can be driven, with the
// pointers and the statuses of a module, without a GPU. `failOnBuffer` makes a buffer fail with a RangeError that is not
// a limit.
export function fakeProvider({ failOnBuffer = false, maxWorkgroupStorage = 16384, maxWorkgroupY = 256, maxGroups = 65535, dispatches = null } = {}) {
  globalThis.GPUBufferUsage ??= { MAP_READ: 1, COPY_SRC: 4, COPY_DST: 8, UNIFORM: 64, STORAGE: 128 };
  globalThis.GPUMapMode ??= { READ: 1 };
  const limits = {
    maxComputeInvocationsPerWorkgroup: 256,
    maxComputeWorkgroupSizeY: maxWorkgroupY,
    maxComputeWorkgroupStorageSize: maxWorkgroupStorage,
    maxStorageBufferBindingSize: 134217728,
    maxBufferSize: 268435456,
    maxComputeWorkgroupsPerDimension: maxGroups,
  };
  const device = {
    limits,
    features: new Set(),
    pushErrorScope() {},
    async popErrorScope() { return null; },
    createBuffer({ size }) {
      if (failOnBuffer) throw new RangeError("Array buffer allocation failed");
      return { data: new Uint8Array(size), destroy() {}, async mapAsync() {}, getMappedRange() { return this.data.buffer; }, unmap() {} };
    },
    queue: {
      writeBuffer(buffer, offset, data) { buffer.data.set(new Uint8Array(data.buffer, data.byteOffset, data.byteLength), offset); },
      submit(commands) { for (const execute of commands) execute(); },
      async onSubmittedWorkDone() {},
    },
    createShaderModule: ({ code }) => ({ code, async getCompilationInfo() { return { messages: [] }; } }),
    async createComputePipelineAsync({ compute }) {
      const code = compute.module?.code ?? "";
      const wgMatch = /@workgroup_size\(\s*(\d+)\s*(?:,\s*(\d+)\s*(?:,\s*(\d+)\s*)?)?\)/.exec(code);
      if (wgMatch) {
        const y = Number(wgMatch[2] ?? 1);
        if (y > limits.maxComputeWorkgroupSizeY) {
          throw new Error(`pipeline validation error: workgroup_size.y (${y}) exceeds maxComputeWorkgroupSizeY (${limits.maxComputeWorkgroupSizeY})`);
        }
      }
      let sharedBytes = 0;
      for (const [, vec, elem, count] of code.matchAll(/var<workgroup>\s+\w+\s*:\s*array<\s*(vec4<)?(i32|u32|f32|f16)>?\s*,\s*(\d+)\s*>/g)) {
        sharedBytes += (vec ? 4 : 1) * (elem === "f16" ? 2 : 4) * Number(count);
      }
      if (sharedBytes > limits.maxComputeWorkgroupStorageSize) {
        throw new Error(`pipeline validation error: workgroup storage (${sharedBytes} B) exceeds maxComputeWorkgroupStorageSize (${limits.maxComputeWorkgroupStorageSize} B)`);
      }
      return { entry: compute.entryPoint, getBindGroupLayout: () => ({}) };
    },
    createBindGroup: ({ entries }) => ({ entries }),
    createCommandEncoder() {
      let group;
      let pipeline;
      let copy;
      return {
        beginComputePass: () => ({
          setPipeline(value) { pipeline = value; },
          setBindGroup(index, value) { group = value; },
          dispatchWorkgroups(x, y = 1) { dispatches?.push({ x, y }); },
          end() {},
        }),
        copyBufferToBuffer(from, fromOffset, to, toOffset, size) { copy = { from, to, size }; },
        finish: () => () => {
          const binding = number => group.entries.find(entry => entry.binding === number).resource.buffer;
          if (pipeline?.entry === "matmul_main") {
            const [m, k, n] = new Uint32Array(binding(3).data.buffer, 0, 3);
            const left = new Int32Array(binding(0).data.buffer);
            const right = new Int32Array(binding(1).data.buffer);
            const output = new Int32Array(binding(2).data.buffer);
            for (let i = 0; i < m; i++) {
              for (let j = 0; j < n; j++) {
                let acc = 0;
                for (let p = 0; p < k; p++) acc = (acc + Math.imul(left[i * k + p], right[p * n + j])) | 0;
                output[i * n + j] = acc;
              }
            }
          } else {
            const count = new Uint32Array(binding(2).data.buffer, 0, 1)[0];
            const output = new Int32Array(binding(1).data.buffer);
            for (let index = 0; index < count; index++) output[index] = index;
          }
          copy.to.data.set(copy.from.data.subarray(0, copy.size));
        },
      };
    },
    destroy() {},
  };
  const adapter = { limits, features: new Set(), info: {}, async requestDevice() { return device; } };
  return { async requestAdapter() { return adapter; } };
}
