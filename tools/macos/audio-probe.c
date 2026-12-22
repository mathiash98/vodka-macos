/* Exercise the same x64 WASAPI path as the game. No stream or playback. */
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <stdio.h>

int main(void)
{
    IMMDeviceEnumerator *devices = NULL;
    IMMDevice *device = NULL;
    IAudioClient *client = NULL;
    WAVEFORMATEX *format = NULL;
    HRESULT hr = CoInitializeEx(NULL, COINIT_MULTITHREADED);

    if (FAILED(hr)) return 1;
    hr = CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_INPROC_SERVER,
                          &IID_IMMDeviceEnumerator, (void **)&devices);
    if (SUCCEEDED(hr))
        hr = IMMDeviceEnumerator_GetDefaultAudioEndpoint(devices, eRender, eMultimedia, &device);
    if (SUCCEEDED(hr))
        hr = IMMDevice_Activate(device, &IID_IAudioClient, CLSCTX_ALL, NULL, (void **)&client);
    if (SUCCEEDED(hr))
        hr = IAudioClient_GetMixFormat(client, &format);
    if (SUCCEEDED(hr) && format && format->nSamplesPerSec && format->nChannels)
        printf("VODKA audio probe passed (%lu Hz, %u channels)\n", format->nSamplesPerSec,
               (unsigned)format->nChannels);
    else
        fprintf(stderr, "WASAPI mix format unavailable (%#lx)\n", (unsigned long)hr);

    CoTaskMemFree(format);
    if (client) IAudioClient_Release(client);
    if (device) IMMDevice_Release(device);
    if (devices) IMMDeviceEnumerator_Release(devices);
    CoUninitialize();
    return FAILED(hr);
}
