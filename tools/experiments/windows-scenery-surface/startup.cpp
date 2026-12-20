// SPDX-License-Identifier: MPL-2.0
// Standalone companion to the exact D3D11 conversion path used in the GPUI
// window. Builds in a temporary directory. Outputs are bounded, local image
// evidence.
#include "surface.cpp"
#include <filesystem>
#include <fstream>
#include <mftransform.h>
#include <psapi.h>
#include <vector>

namespace fs = std::filesystem;
constexpr UINT W = 160, H = 90;

static ComPtr<IMFSample> next_sample(IMFSourceReader *reader) {
  for (int attempt = 0; attempt < 16; ++attempt) {
    DWORD flags = 0;
    ComPtr<IMFSample> sample;
    CHECK(reader->ReadSample(MF_SOURCE_READER_FIRST_VIDEO_STREAM, 0, nullptr,
                             &flags, nullptr, &sample));
    if (flags & (MF_SOURCE_READERF_ERROR | MF_SOURCE_READERF_ENDOFSTREAM))
      throw Failure{E_FAIL, "unexpected end of bounded media"};
    if (sample)
      return sample;
  }
  throw Failure{E_FAIL, "no sample in bounded read"};
}

static void identify_transform(IMFSourceReader *reader) {
  ComPtr<IMFSourceReaderEx> extended;
  if (FAILED(reader->QueryInterface(IID_PPV_ARGS(&extended))))
    return;
  for (DWORD i = 0; i < 8; ++i) {
    GUID category{};
    ComPtr<IMFTransform> transform;
    if (FAILED(extended->GetTransformForStream(
            MF_SOURCE_READER_FIRST_VIDEO_STREAM, i, &category, &transform)))
      break;
    ComPtr<IPersist> persist;
    GUID clsid{};
    if (SUCCEEDED(transform.As(&persist)) &&
        SUCCEEDED(persist->GetClassID(&clsid))) {
      wchar_t id[40]{};
      StringFromGUID2(clsid, id, 40);
      std::fprintf(stderr, "transform[%lu]=%ls\n", i, id);
    } else {
      std::fprintf(stderr, "transform[%lu] registered id unavailable\n", i);
    }
  }
}

static void capture_reader(const fs::path &clip, const fs::path &dir,
                           UINT count, bool packets) {
  ComPtr<IMFAttributes> attributes;
  CHECK(MFCreateAttributes(&attributes, 2));
  CHECK(attributes->SetUINT32(MF_SOURCE_READER_DISABLE_DXVA, TRUE));
  CHECK(attributes->SetUINT32(MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, FALSE));
  ComPtr<IMFSourceReader> reader;
  CHECK(MFCreateSourceReaderFromURL(clip.c_str(), attributes.Get(), &reader));
  ComPtr<IMFMediaType> type;
  if (packets) {
    CHECK(reader->GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, 0,
                                     &type));
    GUID sub{};
    CHECK(type->GetGUID(MF_MT_SUBTYPE, &sub));
    if (sub != MFVideoFormat_H264)
      throw Failure{E_INVALIDARG, "expected H264 native media"};
  } else {
    CHECK(MFCreateMediaType(&type));
    CHECK(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    CHECK(type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12));
  }
  CHECK(reader->SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                                    nullptr, type.Get()));
  if (!packets)
    identify_transform(reader.Get());
  ComPtr<IMFMediaType> actual;
  CHECK(reader->GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                                    &actual));
  UINT width, height;
  CHECK(MFGetAttributeSize(actual.Get(), MF_MT_FRAME_SIZE, &width, &height));
  std::ofstream meta(dir / "source.csv");
  std::ofstream out(dir / (packets ? "native.bin" : "sampled-luma.bin"),
                    std::ios::binary);
  meta.exceptions(std::ios::failbit | std::ios::badbit);
  out.exceptions(std::ios::failbit | std::ios::badbit);
  meta << "index,pts_100ns,dts_100ns,clean,bytes\n";
  for (UINT i = 0; i < count; ++i) {
    auto sample = next_sample(reader.Get());
    LONGLONG pts;
    CHECK(sample->GetSampleTime(&pts));
    UINT64 dts = 0;
    const bool has_dts =
        SUCCEEDED(sample->GetUINT64(MFSampleExtension_DecodeTimestamp, &dts));
    UINT32 clean = 0;
    sample->GetUINT32(MFSampleExtension_CleanPoint, &clean);
    ComPtr<IMFMediaBuffer> buffer;
    CHECK(sample->ConvertToContiguousBuffer(&buffer));
    DWORD size;
    CHECK(buffer->GetCurrentLength(&size));
    meta << i << ',' << pts << ',';
    if (has_dts)
      meta << static_cast<LONGLONG>(dts);
    meta << ',' << clean << ',' << size << '\n';
    if (packets) {
      BYTE *data = nullptr;
      CHECK(buffer->Lock(&data, nullptr, nullptr));
      out.write(reinterpret_cast<const char *>(data), size);
      CHECK(buffer->Unlock());
    } else {
      ComPtr<IMF2DBuffer> plane;
      CHECK(buffer.As(&plane));
      BYTE *first = nullptr;
      LONG stride = 0;
      CHECK(plane->Lock2D(&first, &stride));
      for (UINT y = 0; y < H; ++y)
        for (UINT x = 0; x < W; ++x)
          out.put(static_cast<char>(
              first[(size_t)(y * height / H) * stride + x * width / W]));
      CHECK(plane->Unlock2D());
    }
  }
}

static ComPtr<IDXGIAdapter1> adapter(DWORD vendor, DWORD device) {
  ComPtr<IDXGIFactory1> factory;
  CHECK(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
  for (UINT i = 0;; ++i) {
    ComPtr<IDXGIAdapter1> candidate;
    CHECK(factory->EnumAdapters1(i, &candidate));
    DXGI_ADAPTER_DESC1 desc{};
    CHECK(candidate->GetDesc1(&desc));
    if (desc.VendorId == vendor && desc.DeviceId == device)
      return candidate;
  }
}

static void snapshot(std::ofstream &log, IDXGIAdapter3 *adapter, int cycle,
                     const char *phase, Clock::time_point start) {
  DXGI_QUERY_VIDEO_MEMORY_INFO local{}, nonlocal{};
  CHECK(adapter->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                                      &local));
  CHECK(adapter->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
                                      &nonlocal));
  PROCESS_MEMORY_COUNTERS_EX mem{};
  mem.cb = sizeof(mem);
  if (!GetProcessMemoryInfo(GetCurrentProcess(),
                            reinterpret_cast<PROCESS_MEMORY_COUNTERS *>(&mem),
                            sizeof(mem)))
    throw Failure{HRESULT_FROM_WIN32(GetLastError()), "GetProcessMemoryInfo"};
  FILETIME creation, exit, kernel, user;
  if (!GetProcessTimes(GetCurrentProcess(), &creation, &exit, &kernel, &user))
    throw Failure{HRESULT_FROM_WIN32(GetLastError()), "GetProcessTimes"};
  auto ticks = [](FILETIME time) {
    return (static_cast<UINT64>(time.dwHighDateTime) << 32) |
           time.dwLowDateTime;
  };
  log << cycle << ',' << phase << ','
      << std::chrono::duration<double>(Clock::now() - start).count() << ','
      << ticks(kernel) + ticks(user) << ',' << mem.PrivateUsage << ','
      << local.CurrentUsage << ',' << nonlocal.CurrentUsage << '\n';
}

static void capture_surface(const fs::path &clip, const fs::path &dir,
                            UINT count, DWORD vendor, DWORD device) {
  auto selected = adapter(vendor, device);
  ComPtr<ID3D11Device> graphics;
  ComPtr<ID3D11DeviceContext> context;
  CHECK(D3D11CreateDevice(
      selected.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
      D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
      nullptr, 0, D3D11_SDK_VERSION, &graphics, nullptr, &context));
  ComPtr<IDXGIAdapter3> budgets;
  CHECK(selected.As(&budgets));
  std::ofstream life(dir / "lifecycle.csv");
  life.exceptions(std::ios::failbit | std::ios::badbit);
  life << "cycle,phase,elapsed_s,cpu_100ns,private_bytes,gpu_local_bytes,gpu_"
          "nonlocal_bytes\n";
  auto start = Clock::now();
  for (int cycle = 0; cycle < 2; ++cycle) {
    snapshot(life, budgets.Get(), cycle, "before-open", start);
    const fs::path stem = dir / (cycle ? "reopened" : "cold");
    std::ofstream out(stem.wstring() + L".bgra", std::ios::binary);
    std::ofstream meta(stem.wstring() + L".csv");
    out.exceptions(std::ios::failbit | std::ios::badbit);
    meta.exceptions(std::ios::failbit | std::ios::badbit);
    meta << "index,pts_100ns\n";
    {
      Experiment experiment;
      experiment.path = clip;
      experiment.readback = true;
      experiment.open(graphics.Get(), context.Get());
      identify_transform(experiment.reader.Get());
      experiment.configure(960, 540);
      for (UINT i = 0; i < count; ++i) {
        experiment.decode(context.Get());
        D3D11_MAPPED_SUBRESOURCE map{};
        CHECK(
            context->Map(experiment.staging.Get(), 0, D3D11_MAP_READ, 0, &map));
        char row[W * 4];
        for (UINT y = 0; y < H; ++y) {
          const char *start =
              static_cast<char *>(map.pData) + y * 6 * map.RowPitch;
          for (UINT x = 0; x < W; ++x)
            std::memcpy(row + x * 4, start + x * 6 * 4, 4);
          out.write(row, sizeof(row));
        }
        context->Unmap(experiment.staging.Get(), 0);
        meta << i << ',' << experiment.sample_time << '\n';
      }
      snapshot(life, budgets.Get(), cycle, "decoded", start);
    }
    CHECK(MFShutdown()); // Paired with Experiment::open. Keep only the renderer
                         // device/context.
    context->ClearState();
    context->Flush();
    snapshot(life, budgets.Get(), cycle, "released", start);
    std::this_thread::sleep_for(std::chrono::seconds(2));
    snapshot(life, budgets.Get(), cycle, "idle", start);
  }
  context.Reset();
  graphics.Reset();
  snapshot(life, budgets.Get(), 2, "device-released", start);
  std::this_thread::sleep_for(std::chrono::seconds(2));
  snapshot(life, budgets.Get(), 2, "device-idle", start);
}

int wmain(int argc, wchar_t **argv) {
  if (argc != 7) {
    std::fprintf(stderr, "startup.exe packets|software|surface input.mp4 "
                         "NEW_OUTPUT_DIR count vendor_hex device_hex\n");
    return 2;
  }
  try {
    const fs::path input = fs::absolute(argv[2]), out = fs::absolute(argv[3]);
    const auto count = std::stoul(argv[4]);
    if (!fs::is_regular_file(input) || count < 1 || count > 300 ||
        !fs::create_directory(out))
      return 2;
    CHECK(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
    std::wstring mode = argv[1];
    if (mode == L"surface")
      capture_surface(input, out, count, std::stoul(argv[5], nullptr, 16),
                      std::stoul(argv[6], nullptr, 16));
    else if (mode == L"packets" || mode == L"software") {
      CHECK(MFStartup(MF_VERSION));
      capture_reader(input, out, count, mode == L"packets");
      CHECK(MFShutdown());
    } else
      return 2;
    CoUninitialize();
  } catch (const Failure &f) {
    std::fprintf(stderr, "error=%08lx op=%s\n", (unsigned long)f.hr,
                 f.operation);
    return 1;
  } catch (const std::exception &e) {
    std::fprintf(stderr, "%s\n", e.what());
    return 1;
  }
}
