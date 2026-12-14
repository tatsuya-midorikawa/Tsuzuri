#pragma once

#include <cstddef>
#include <cstdint>
#include <span>
#include <vector>

namespace tzbench::regex_engine {

inline constexpr int kMaxGroups = 16;
inline constexpr int kMaxLits = 16;
inline constexpr int kMaxLitLen = 32;
inline constexpr int kDfaCap = 256;
inline constexpr int kDfaTableSize = kDfaCap * 256;

class Regex;

struct Scratch {
    struct LazyDfa {
        std::vector<int32_t> nfa_off;
        std::vector<int32_t> nfa_len;
        std::vector<int32_t> nfa_pool;
        std::vector<uint8_t> is_match;
        std::vector<uint8_t> spawn_mode;
        std::vector<uint8_t> first_match;
        int state_count = 0;
        std::vector<int32_t> trans;
    };
    LazyDfa fwd;
    LazyDfa rev;
    std::vector<int32_t> curr_states;
    std::vector<int32_t> next_states;
    std::vector<uint32_t> visited;
    uint32_t visit_gen = 1;
    std::vector<ptrdiff_t> vm_curr_slots;
    std::vector<ptrdiff_t> vm_next_slots;

    explicit Scratch(const Regex &re);
    void reset() noexcept;
};

class Regex {
public:
    static Regex compile(std::span<const uint8_t> pat);

    int num_groups() const noexcept { return num_groups_; }

    bool find_at(std::span<const uint8_t> text, size_t start_pos,
                 Scratch &sc, size_t &out_start, size_t &out_end) const;

    bool captures_at(std::span<const uint8_t> text, size_t start_pos,
                     Scratch &sc, std::span<ptrdiff_t> out_slots) const;

    size_t scan_stats(std::span<const uint8_t> text, Scratch &sc,
                      bool with_captures, uint32_t &out_checksum) const;

    struct NfaInst {
        uint8_t op = 0;
        uint8_t byte_val = 0;
        uint16_t slot_or_cls = 0;
        int32_t out1 = -1;
        int32_t out2 = -1;
    };
    struct Bitmap256 { uint64_t w[4]{}; };

    int num_groups_ = 1;
    bool has_assertions_ = false;
    bool start_bol_ = false;
    std::vector<NfaInst> vm_insts_;
    int vm_start_ = 0;
    std::vector<NfaInst> fwd_insts_;
    int fwd_start_ = 0;
    std::vector<NfaInst> rev_insts_;
    int rev_start_ = 0;
    std::vector<Bitmap256> classes_;
    uint8_t byte_cls_[256]{};
    uint8_t cls_rep_[256]{};

    int pre_mode_ = 0;
    bool word_left_ = false;
    bool word_right_ = false;
    int lit_count_ = 0;
    uint8_t lits_[kMaxLits][kMaxLitLen]{};
    uint8_t lit_lens_[kMaxLits]{};
    int fixed_offset_ = 0;
    alignas(16) uint8_t teddy_lo0_[16]{};
    alignas(16) uint8_t teddy_hi0_[16]{};
    alignas(16) uint8_t teddy_lo1_[16]{};
    alignas(16) uint8_t teddy_hi1_[16]{};
    bool teddy_two_byte_ = false;

    int start_ranges_ = 0;
    uint8_t sr_lo0_ = 0, sr_hi0_ = 0, sr_lo1_ = 0, sr_hi1_ = 0;

    bool onepass_ok_ = false;
    std::vector<uint64_t> onepass_table_;
    std::vector<uint8_t> onepass_has_match_;
    std::vector<uint8_t> onepass_match_wins_;
    std::vector<uint32_t> onepass_match_saves_;
};

} // namespace tzbench::regex_engine
