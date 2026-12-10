// SPDX-License-Identifier: MPL-2.0
// Isolated single-window experiment. All content comes from one reviewed local
// fixture.
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <d3d11_1.h>
#include <dxgi1_4.h>
#include <future>
#include <memory>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mutex>
#include <string>
#include <thread>
#include <windows.h>
#include <wrl/client.h>

using Microsoft::WRL::ComPtr;
using Clock = std::chrono::steady_clock;
struct Failure {
  HRESULT hr;
  const char *operation;
};
static void check(HRESULT hr, const char *op) {
  if (FAILED(hr))
    throw Failure{hr, op};
}
#define CHECK(x) check((x), #x)

// The GPUI window owns an STA. MF enumeration can pump window messages there.
// Serialize MF setup/reads on one MTA thread. The diagnostic deliberately waits
// for a reply in paint; production needs an asynchronous ready-frame handoff.
class MediaThread {
  std::mutex mutex;
  std::condition_variable wake;
  std::packaged_task<void()> pending;
  bool stopping = false;
  std::thread thread;

public:
  MediaThread()
      : thread([this] {
          const HRESULT com = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
          for (;;) {
            std::packaged_task<void()> job;
            {
              std::unique_lock<std::mutex> held(mutex);
              wake.wait(held, [this] { return stopping || pending.valid(); });
              if (stopping)
                break;
              job = std::move(pending);
            }
            job();
          }
          if (SUCCEEDED(com))
            CoUninitialize();
        }) {}
  template <class F> void call(F method) {
    std::packaged_task<void()> job(std::move(method));
    auto result = job.get_future();
    {
      std::lock_guard<std::mutex> held(mutex);
      pending = std::move(job);
    }
    wake.notify_one();
    result.get();
  }
  ~MediaThread() {
    {
      std::lock_guard<std::mutex> held(mutex);
      stopping = true;
    }
    wake.notify_one();
    thread.join();
  }
};
static std::unique_ptr<MediaThread> media;
struct Experiment {
  std::wstring path;
  bool readback = false;
  bool loop_trial = false, hold_landmarks = false;
  unsigned completed_loops = 0, loop_start = 0;
  Clock::time_point last_ready{};
  LONGLONG freeze_at = -1;
  LONGLONG sample_time = -1;
  bool mf_started = false;

  HRESULT failure = S_OK;
  unsigned frames = 0, paints = 0, readbacks = 0;
  unsigned long long cpu_transfer = 0;
  Clock::time_point next{}, first{}, previous{};
  double max_gap_ms = 0;
  ComPtr<ID3D11Device> device;
  ComPtr<ID3D11VideoDevice> video;
  ComPtr<ID3D11VideoContext> video_context;
  ComPtr<IMFDXGIDeviceManager> manager;
  ComPtr<IMFSourceReader> reader;
  ComPtr<ID3D11VideoProcessorEnumerator> enumerator;
  ComPtr<ID3D11VideoProcessor> processor;
  ComPtr<ID3D11Texture2D> converted, staging, uploaded;
  ComPtr<ID3D11VideoProcessorOutputView> output;
  UINT src_width = 0, src_height = 0, width = 0, height = 0;
  UINT fps_num = 0, fps_den = 0;

  void open(ID3D11Device *graphics, ID3D11DeviceContext *context) {
    device = graphics;
    CHECK(device.As(&video));
    CHECK(context->QueryInterface(IID_PPV_ARGS(&video_context)));
    ComPtr<ID3D10Multithread> multithread;
    CHECK(context->QueryInterface(IID_PPV_ARGS(&multithread)));
    multithread->SetMultithreadProtected(TRUE);
    CHECK(MFStartup(MF_VERSION));
    mf_started = true;
    UINT token = 0;
    CHECK(MFCreateDXGIDeviceManager(&token, &manager));
    CHECK(manager->ResetDevice(device.Get(), token));
    ComPtr<IMFAttributes> attributes;
    CHECK(MFCreateAttributes(&attributes, 3));
    CHECK(attributes->SetUnknown(MF_SOURCE_READER_D3D_MANAGER, manager.Get()));
    CHECK(attributes->SetUINT32(MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, TRUE));
    CHECK(attributes->SetUINT32(MF_SOURCE_READER_DISABLE_DXVA, FALSE));
    CHECK(MFCreateSourceReaderFromURL(path.c_str(), attributes.Get(), &reader));
    // The qualified fixture has one video stream and no audio.
    ComPtr<IMFMediaType> type;
    CHECK(MFCreateMediaType(&type));
    CHECK(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    CHECK(type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12));
    CHECK(reader->SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                                      nullptr, type.Get()));
    ComPtr<IMFMediaType> actual;
    CHECK(reader->GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                                      &actual));
    CHECK(MFGetAttributeSize(actual.Get(), MF_MT_FRAME_SIZE, &src_width,
                             &src_height));
    CHECK(MFGetAttributeRatio(actual.Get(), MF_MT_FRAME_RATE, &fps_num,
                              &fps_den));
    if (!fps_num || !fps_den || !src_width || !src_height)
      throw Failure{E_INVALIDARG, "empty media geometry or cadence"};
    ComPtr<IDXGIDevice> dxgi;
    ComPtr<IDXGIAdapter> adapter;
    DXGI_ADAPTER_DESC desc{};
    CHECK(device.As(&dxgi));
    CHECK(dxgi->GetAdapter(&adapter));
    CHECK(adapter->GetDesc(&desc));
    std::fprintf(stderr, "adapter=%04x:%04x decoded=%ux%u fps=%u/%u\n",
                 desc.VendorId, desc.DeviceId, src_width, src_height, fps_num,
                 fps_den);
  }

  void configure(UINT w, UINT h) {
    // Fixed display study. Terminate if resized rather than reusing an
    // incompatible view.
    if (width && (width != w || height != h))
      throw Failure{E_INVALIDARG, "size changed"};
    if (output)
      return;
    width = w;
    height = h;
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC content{};
    content.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
    content.InputWidth = src_width;
    content.InputHeight = src_height;
    content.InputFrameRate = {fps_num, fps_den};
    content.OutputWidth = w;
    content.OutputHeight = h;
    content.OutputFrameRate = content.InputFrameRate;
    content.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
    CHECK(video->CreateVideoProcessorEnumerator(&content, &enumerator));
    CHECK(video->CreateVideoProcessor(enumerator.Get(), 0, &processor));
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width = w;
    desc.Height = h;
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.BindFlags = D3D11_BIND_RENDER_TARGET;
    CHECK(device->CreateTexture2D(&desc, nullptr, &converted));
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC view{};
    view.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
    CHECK(video->CreateVideoProcessorOutputView(
        converted.Get(), enumerator.Get(), &view, &output));
    if (readback) {
      desc.BindFlags = 0;
      CHECK(device->CreateTexture2D(&desc, nullptr, &uploaded));
      desc.Usage = D3D11_USAGE_STAGING;
      desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
      CHECK(device->CreateTexture2D(&desc, nullptr, &staging));
    }
    ComPtr<ID3D11VideoContext1> context1;
    CHECK(video_context.As(&context1));
    // The reviewed fixture is limited-range BT.709 YUV and the GPUI backbuffer
    // is SDR BGRA.
    context1->VideoProcessorSetStreamColorSpace1(
        processor.Get(), 0, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
    context1->VideoProcessorSetOutputColorSpace1(
        processor.Get(), DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
    RECT source{0, 0, (LONG)src_width, (LONG)src_height},
        dest{0, 0, (LONG)w, (LONG)h};
    video_context->VideoProcessorSetStreamFrameFormat(
        processor.Get(), 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
    video_context->VideoProcessorSetStreamSourceRect(processor.Get(), 0, TRUE,
                                                     &source);
    video_context->VideoProcessorSetStreamDestRect(processor.Get(), 0, TRUE,
                                                   &dest);
    video_context->VideoProcessorSetOutputTargetRect(processor.Get(), TRUE,
                                                     &dest);
    video_context->VideoProcessorSetStreamAutoProcessingMode(processor.Get(), 0,
                                                             FALSE);
  }

  void decode(ID3D11DeviceContext *context) {
    ComPtr<IMFSample> sample;
    // The loop witness covers exactly one qualified 1,440-frame local fixture.
    for (unsigned i = 0; !sample && i < 16; ++i) {
      DWORD flags = 0;
      CHECK(reader->ReadSample(MF_SOURCE_READER_FIRST_VIDEO_STREAM, 0, nullptr,
                               &flags, nullptr, &sample));
      if (flags)
        std::fprintf(stderr, "reader_flags=%08lx frame=%u\n",
                     (unsigned long)flags, frames);
      if (flags & MF_SOURCE_READERF_ERROR)
        throw Failure{E_FAIL, "stream failed during the trial"};
      if ((flags & MF_SOURCE_READERF_ENDOFSTREAM) && !sample) {
        if (!loop_trial || frames - loop_start != 1440 || completed_loops >= 3)
          throw Failure{E_UNEXPECTED,
                        "unexpected loop length or end of study input"};
        PROPVARIANT position{};
        position.vt = VT_I8;
        CHECK(reader->SetCurrentPosition(GUID_NULL, position));
        loop_start = frames;
        ++completed_loops;
        continue;
      }
      if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
        ComPtr<IMFMediaType> current;
        CHECK(reader->GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                                          &current));
        GUID subtype{};
        UINT w, h, num, den;
        CHECK(current->GetGUID(MF_MT_SUBTYPE, &subtype));
        CHECK(MFGetAttributeSize(current.Get(), MF_MT_FRAME_SIZE, &w, &h));
        CHECK(MFGetAttributeRatio(current.Get(), MF_MT_FRAME_RATE, &num, &den));
        if (subtype != MFVideoFormat_NV12 || w != src_width ||
            h != src_height || num != fps_num || den != fps_den)
          throw Failure{E_UNEXPECTED,
                        "format change outside the qualified fixture"};
      }
    }
    if (!sample)
      throw Failure{E_FAIL, "reader did not return a sample"};
    CHECK(sample->GetSampleTime(&sample_time));
    if (!frames || (freeze_at >= 0 && sample_time >= freeze_at))
      std::fprintf(stderr, "sample_pts_100ns=%lld frame_index=%u\n",
                   sample_time, frames);
    ComPtr<IMFMediaBuffer> buffer;
    ComPtr<IMFDXGIBuffer> dxgi;
    ComPtr<ID3D11Texture2D> texture;
    CHECK(sample->GetBufferByIndex(0, &buffer));
    CHECK(buffer.As(&dxgi));
    CHECK(dxgi->GetResource(IID_PPV_ARGS(&texture)));
    UINT index = 0;
    CHECK(dxgi->GetSubresourceIndex(&index));
    D3D11_TEXTURE2D_DESC desc{};
    texture->GetDesc(&desc);
    ComPtr<ID3D11Device> owner;
    texture->GetDevice(&owner);
    if (desc.Format != DXGI_FORMAT_NV12 || !desc.MipLevels ||
        index >= desc.ArraySize * desc.MipLevels || owner.Get() != device.Get())
      throw Failure{E_UNEXPECTED, "sample is not same-device NV12"};
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC view{};
    view.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
    view.Texture2D.MipSlice = index % desc.MipLevels;
    view.Texture2D.ArraySlice = index / desc.MipLevels;
    ComPtr<ID3D11VideoProcessorInputView> input;
    CHECK(video->CreateVideoProcessorInputView(texture.Get(), enumerator.Get(),
                                               &view, &input));
    D3D11_VIDEO_PROCESSOR_STREAM stream{};
    stream.Enable = TRUE;
    stream.pInputSurface = input.Get();
    CHECK(video_context->VideoProcessorBlt(processor.Get(), output.Get(),
                                           frames, 1, &stream));
    if (readback) {
      context->CopyResource(staging.Get(), converted.Get());
      D3D11_MAPPED_SUBRESOURCE map{};
      CHECK(context->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &map));
      context->UpdateSubresource(uploaded.Get(), 0, nullptr, map.pData,
                                 map.RowPitch, 0);
      context->Unmap(staging.Get(), 0);
      readbacks++;
      cpu_transfer += 2ull * width * height * 4;
    }
    if (!frames)
      std::fprintf(stderr, "DXGI NV12 %ux%u slice=%u array=%u output=%ux%u\n",
                   desc.Width, desc.Height, index, desc.ArraySize, width,
                   height);
    ++frames;
  }

  void paint(ID3D11Device *graphics, ID3D11DeviceContext *context,
             ID3D11Texture2D *target, const int *bounds, const int *clip) {
    if (!device)
      media->call([&] { open(graphics, context); });
    if (graphics != device.Get())
      throw Failure{E_FAIL, "device changed"};
    if (bounds[2] <= bounds[0] || bounds[3] <= bounds[1])
      return;
    configure(bounds[2] - bounds[0], bounds[3] - bounds[1]);
    const auto now = Clock::now();
    if (!frames ||
        ((freeze_at < 0 || sample_time < freeze_at) && now >= next)) {
      if (!frames) {
        first = now;
        next = now;
      } else
        max_gap_ms = std::max(
            max_gap_ms,
            std::chrono::duration<double, std::milli>(now - previous).count());
      previous = now;
      media->call([&] { decode(context); });
      const auto period =
          std::chrono::nanoseconds(1000000000ll * fps_den / fps_num);
      next += period;
      if (next < now)
        next = now + period;
      if (loop_trial) {
        const auto ready = Clock::now();
        const auto index = frames - loop_start - 1;
        if (index < 2 || index >= 1438)
          std::fprintf(
              stderr, "loop=%u index=%u pts=%lld ready_ms=%.3f gap_ms=%.3f\n",
              completed_loops, index, sample_time,
              std::chrono::duration<double, std::milli>(ready - first).count(),
              frames == 1 ? 0.
                          : std::chrono::duration<double, std::milli>(
                                ready - last_ready)
                                .count());
        if (hold_landmarks && (index == 0 || index == 1439))
          next = ready + std::chrono::milliseconds(1100);
        last_ready = ready;
      }
    }
    if (blit(context, target, readback ? uploaded.Get() : converted.Get(),
             bounds, clip))
      ++paints;
  }
  static bool blit(ID3D11DeviceContext *context, ID3D11Texture2D *target,
                   ID3D11Texture2D *source, const int *bounds,
                   const int *clip) {
    D3D11_TEXTURE2D_DESC back{};
    target->GetDesc(&back);
    const int l = std::max({0, bounds[0], clip[0]}),
              t = std::max({0, bounds[1], clip[1]});
    const int r = std::min({(int)back.Width, bounds[2], clip[2]});
    const int b = std::min({(int)back.Height, bounds[3], clip[3]});
    if (r <= l || b <= t)
      return false;
    D3D11_BOX box{(UINT)(l - bounds[0]), (UINT)(t - bounds[1]), 0,
                  (UINT)(r - bounds[0]), (UINT)(b - bounds[1]), 1};
    ComPtr<ID3D11RenderTargetView> rtv;
    context->OMGetRenderTargets(1, &rtv, nullptr);
    context->OMSetRenderTargets(0, nullptr, nullptr);
    context->CopySubresourceRegion(target, 0, l, t, 0, source, 0, &box);
    ID3D11RenderTargetView *restore = rtv.Get();
    context->OMSetRenderTargets(1, &restore, nullptr);
    return true;
  }
};
#include "async_scheduler.h"
static std::unique_ptr<AsyncScheduler> scheduler;
static std::unique_ptr<Experiment> trial;
extern "C" void carbon_research_init(const wchar_t *file, bool readback,
                                     LONGLONG freeze_at, bool loop_trial,
                                     bool hold_landmarks, bool asynchronous,
                                     void (*wake)()) {
  if (asynchronous) {
    scheduler = std::make_unique<AsyncScheduler>(file, hold_landmarks, wake);
    return;
  }
  media = std::make_unique<MediaThread>();
  trial = std::make_unique<Experiment>();
  trial->path = file;
  trial->readback = readback;
  trial->freeze_at = freeze_at;
  trial->loop_trial = loop_trial;
  trial->hold_landmarks = hold_landmarks;
}
extern "C" HRESULT carbon_research_surface(ID3D11Device *device,
                                           ID3D11DeviceContext *context,
                                           ID3D11Texture2D *target,
                                           const int *bounds, const int *clip) {
  if (scheduler) {
    try {
      return scheduler->paint(device, context, target, bounds, clip);
    } catch (const Failure &error) {
      std::fprintf(stderr, "surface_error=%08lx operation=%s\n",
                   (unsigned long)error.hr, error.operation);
      return error.hr;
    }
  }
  if (!trial)
    return E_UNEXPECTED;
  if (FAILED(trial->failure))
    return trial->failure;
  try {
    trial->paint(device, context, target, bounds, clip);
    return S_OK;
  } catch (const Failure &err) {
    std::fprintf(stderr, "surface_error=%08lx operation=%s\n",
                 (unsigned long)err.hr, err.operation);
    trial->failure = err.hr;
    return err.hr;
  }
}
extern "C" bool carbon_research_show_frames() {
  return !scheduler || scheduler->active();
}
extern "C" bool carbon_research_watch_window(HWND window) {
  return !scheduler || scheduler->watch(window);
}
extern "C" void carbon_research_finish() {
  if (scheduler) {
    scheduler.reset();
    return;
  }
  if (!trial)
    return;
  std::fprintf(stderr,
               "frames=%u paints=%u readbacks=%u logical_transfer_bytes=%llu "
               "max_decode_start_gap_ms=%.2f\n",
               trial->frames, trial->paints, trial->readbacks,
               trial->cpu_transfer, trial->max_gap_ms);
  const bool started = trial->mf_started;
  media->call([started] {
    trial.reset();
    if (started)
      MFShutdown();
  });
  media.reset();
}
