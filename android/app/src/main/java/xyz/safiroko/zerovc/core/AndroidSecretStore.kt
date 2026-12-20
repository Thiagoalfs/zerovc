package xyz.safiroko.zerovc.core

import android.content.Context
import android.content.SharedPreferences
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import uniffi.zerovc_ffi.FfiException
import uniffi.zerovc_ffi.FfiSecretStore

/**
 * Armazena o token de sessão no Android Keystore via EncryptedSharedPreferences.
 */
class AndroidSecretStore(context: Context) : FfiSecretStore {

    private val prefs: SharedPreferences by lazy {
        val masterKey = MasterKey.Builder(context.applicationContext)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()

        EncryptedSharedPreferences.create(
            context.applicationContext,
            PREFS_NAME,
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM
        )
    }

    override fun load(): String? {
        return try {
            prefs.getString(KEY_SESSION_TOKEN, null)?.takeIf { it.isNotBlank() }
        } catch (_: Exception) {
            null
        }
    }

    override fun save(token: String?) {
        try {
            val editor = prefs.edit()
            if (token.isNullOrBlank()) {
                editor.remove(KEY_SESSION_TOKEN)
            } else {
                editor.putString(KEY_SESSION_TOKEN, token)
            }
            if (!editor.commit()) {
                throw FfiException.Storage("Falha ao persistir token no Keystore.")
            }
        } catch (e: FfiException) {
            throw e
        } catch (e: Exception) {
            throw FfiException.Storage(e.message ?: "Erro ao acessar EncryptedSharedPreferences.")
        }
    }

    companion object {
        private const val PREFS_NAME = "zerovc_secure_store"
        private const val KEY_SESSION_TOKEN = "session_token"
    }
}
