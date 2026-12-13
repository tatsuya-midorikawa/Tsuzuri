#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>

namespace tzbench::deflate {

inline constexpr size_t kWindowSize = 32768;
inline constexpr int kHashBits = 15;
inline constexpr size_t kHashSize = 1u << kHashBits;
inline constexpr size_t kBlockSize = 65535;

struct Scratch {
    std::array<int16_t, kHashSize> head{};
    std::array<uint16_t, kWindowSize> prev{};
    std::array<uint32_t, kBlockSize> tokens{};
};

[[nodiscard]] constexpr size_t max_compressed_size(size_t src_len) noexcept {
    return src_len + (src_len / kBlockSize + 2) * 16 + 128;
}

[[nodiscard]] size_t compress_fast(std::span<const uint8_t> src,
                                   std::span<uint8_t> dst,
                                   Scratch &scratch) noexcept;

[[nodiscard]] size_t compress_default(std::span<const uint8_t> src,
                                      std::span<uint8_t> dst,
                                      Scratch &scratch) noexcept;

[[nodiscard]] std::optional<size_t> decompress(std::span<const uint8_t> src,
                                               std::span<uint8_t> dst) noexcept;

[[nodiscard]] uint32_t crc32(std::span<const uint8_t> data) noexcept;

} // namespace tzbench::deflate
