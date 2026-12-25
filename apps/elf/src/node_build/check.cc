// Compiled in Orbita against four archives just produced from Node sources.
#include "src/base/cpu.h"
#include <hdr/hdr_histogram.h>
#include <llhttp.h>
#include <cstdio>

int main() {
  const v8::base::CPU cpu;
  if (!cpu.has_sse2() || !cpu.vendor()[0]) return 1;
  llhttp_settings_t callbacks;
  llhttp_settings_init(&callbacks);
  llhttp_t parser;
  llhttp_init(&parser, HTTP_REQUEST, &callbacks);
  constexpr char request[] = "GET /orbita HTTP/1.1\r\nHost: local\r\n\r\n";
  if (llhttp_execute(&parser, request, sizeof(request) - 1) != HPE_OK ||
      llhttp_get_method(&parser) != HTTP_GET) return 2;
  hdr_histogram* histogram = nullptr;
  if (hdr_init(1, 1000, 3, &histogram)) return 3;
  const bool recorded = hdr_record_value(histogram, 42);
  const auto max = hdr_max(histogram);
  hdr_close(histogram);
  if (!recorded || max != 42) return 4;
  std::printf("V8 base SSE2, llhttp GET, histogram %lld\n",
              static_cast<long long>(max));
  return 0;
}
