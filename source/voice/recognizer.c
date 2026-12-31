// Keep the release-specific sherpa configuration and result ownership in C.
#include <string.h>
#include "c-api.h"

typedef const SherpaOnnxOnlineRecognizer Model;
typedef const SherpaOnnxOnlineStream Stream;

Model *voice_model(const char *const *paths) {
    SherpaOnnxOnlineRecognizerConfig c = {0};
    c.feat_config.sample_rate = 16000;
    c.feat_config.feature_dim = 80;
    c.model_config.transducer.encoder = paths[0];
    c.model_config.transducer.decoder = paths[1];
    c.model_config.transducer.joiner = paths[2];
    c.model_config.tokens = paths[3];
    c.model_config.model_type = "zipformer2";
    c.model_config.modeling_unit = "bpe";
    c.model_config.bpe_vocab = paths[4];
    c.model_config.provider = "cpu";
    c.model_config.num_threads = 4;
    c.decoding_method = "modified_beam_search";
    c.max_active_paths = 4;
    c.hotwords_score = 2.0f;
    c.enable_endpoint = 1;
    c.rule1_min_trailing_silence = 2.4f;
    c.rule2_min_trailing_silence = 1.0f;
    c.rule3_min_utterance_length = 20.0f;
    return SherpaOnnxCreateOnlineRecognizer(&c);
}

Stream *voice_begin(Model *model) { return SherpaOnnxCreateOnlineStream(model); }
void voice_end(Stream *stream) { SherpaOnnxDestroyOnlineStream(stream); }
void voice_free(Model *model) { SherpaOnnxDestroyOnlineRecognizer(model); }

int voice_feed(Model *model, Stream *stream, int rate, const float *pcm, int count,
               int finish, char *out, size_t capacity) {
    SherpaOnnxOnlineStreamAcceptWaveform(stream, rate, pcm, count);
    if (finish)
        SherpaOnnxOnlineStreamInputFinished(stream);
    if (!finish && !SherpaOnnxIsOnlineStreamReady(model, stream))
        return 0;
    while (SherpaOnnxIsOnlineStreamReady(model, stream))
        SherpaOnnxDecodeOnlineStream(model, stream);
    const SherpaOnnxOnlineRecognizerResult *result = SherpaOnnxGetOnlineStreamResult(model, stream);
    if (!result)
        return -1;
    size_t len = result->text ? strlen(result->text) : 0;
    if (len && len < capacity)
        memcpy(out, result->text, len);
    SherpaOnnxDestroyOnlineRecognizerResult(result);
    if (len >= capacity)
        return -1;
    out[len] = 0;
    if (SherpaOnnxOnlineStreamIsEndpoint(model, stream)) {
        SherpaOnnxOnlineStreamReset(model, stream);
        return 2;
    }
    return 1;
}
