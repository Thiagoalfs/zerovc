package xyz.safiroko.zerovc

import android.app.Application
import xyz.safiroko.zerovc.core.ZeroVcRepository
import xyz.safiroko.zerovc.voice.VoiceManager

class ZeroVcApp : Application() {

    lateinit var repository: ZeroVcRepository
        private set

    lateinit var voiceManager: VoiceManager
        private set

    override fun onCreate() {
        super.onCreate()
        repository = ZeroVcRepository.getInstance(this)
        voiceManager = VoiceManager(this, repository)
        repository.initialize()
    }
}
