/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* Messages between the engine library and the module inside the Verilog
 * simulator (docs/spec/cosim.md, section 5). Both ends run on one machine, and
 * every machine Sumac runs on is little endian, so values are copied as they
 * are.
 *
 *   header   u32 magic, u16 version, u16 type, u32 payload length
 *   HELLO    u32 abi, u32 caps, u64 precision in fs, u32 ports,
 *            per port: u32 dir, kind, width, phase, name length; name
 *   WATCH    u32 n, ids
 *   START    u32 n, changes
 *   ADVANCE  u64 limit
 *   EXCHANGE u64 t, u32 n, changes
 *   RESULT   u32 status, u64 tick, u64 next event, u32 n, changes
 *   FINISH   nothing
 *   ERROR    text
 *
 * A change is an fc_change: u32 id, u32 value, f64 real.
 */
#ifndef SUMAC_WIRE_H
#define SUMAC_WIRE_H

#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <unistd.h>

#define WIRE_MAGIC 0x31534346u /* "FCS1" */
#define WIRE_VERSION 1
#define WIRE_HEADER 12
#define WIRE_MAX (1u << 26)

enum { W_HELLO = 1, W_WATCH, W_START, W_ADVANCE, W_EXCHANGE, W_RESULT, W_FINISH, W_ERROR };

#ifdef MSG_NOSIGNAL
#define WIRE_SEND_FLAGS MSG_NOSIGNAL
#else
#define WIRE_SEND_FLAGS 0 /* SO_NOSIGPIPE is set on the socket instead */
#endif

/* A growing message. */
typedef struct {
    unsigned char *data;
    size_t size, room, at;
    int bad; /* out of memory, or read past the end */
} wire_buffer;

static inline void wire_put(wire_buffer *b, const void *from, size_t n) {
    if (b->size + n > b->room) {
        size_t room = 2 * (b->size + n) + 64;
        unsigned char *data = realloc(b->data, room);
        if (!data) {
            b->bad = 1;
            return;
        }
        b->data = data;
        b->room = room;
    }
    if (n) memcpy(b->data + b->size, from, n);
    b->size += n;
}
static inline void wire_u32(wire_buffer *b, uint32_t v) { wire_put(b, &v, sizeof v); }
static inline void wire_u64(wire_buffer *b, uint64_t v) { wire_put(b, &v, sizeof v); }

static inline const void *wire_take(wire_buffer *b, size_t n) {
    const void *p;
    if (b->bad || n > b->size - b->at) {
        b->bad = 1;
        return NULL;
    }
    p = b->data + b->at;
    b->at += n;
    return p;
}
static inline uint32_t wire_get_u32(wire_buffer *b) {
    uint32_t v = 0;
    const void *p = wire_take(b, sizeof v);
    if (p) memcpy(&v, p, sizeof v);
    return v;
}
static inline uint64_t wire_get_u64(wire_buffer *b) {
    uint64_t v = 0;
    const void *p = wire_take(b, sizeof v);
    if (p) memcpy(&v, p, sizeof v);
    return v;
}

/* Start a message of this type; wire_send fills in its length. */
static inline void wire_begin(wire_buffer *b, uint16_t type) {
    uint16_t version = WIRE_VERSION;
    b->size = 0;
    b->bad = 0;
    wire_u32(b, WIRE_MAGIC);
    wire_put(b, &version, 2);
    wire_put(b, &type, 2);
    wire_u32(b, 0);
}

/* Returns 0, or -1 if the other end is gone. */
static inline int wire_send(int fd, wire_buffer *b) {
    size_t done = 0;
    uint32_t length = (uint32_t)(b->size - WIRE_HEADER);
    if (b->bad) return -1;
    memcpy(b->data + 8, &length, sizeof length);
    while (done < b->size) {
        ssize_t n = send(fd, b->data + done, b->size - done, WIRE_SEND_FLAGS);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return -1;
        done += (size_t)n;
    }
    return 0;
}

#endif
