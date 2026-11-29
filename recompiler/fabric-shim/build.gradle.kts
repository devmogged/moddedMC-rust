// Recompiles one unchanged Fabric mod JAR (-PmodJar=...) together with this shim to C.
plugins {
    java
    id("org.teavm") version "0.16.0"
}
repositories {
    mavenCentral()
    maven("https://libraries.minecraft.net") // Brigadier (MIT)
}

val modJar = file(providers.gradleProperty("modJar").get())
val entrypointsDir = layout.buildDirectory.dir("generated/entrypoints")
val modIdFile = layout.buildDirectory.file("mod-id.txt")

// TeaVM has no reflection, so the fabric.mod.json "main" entrypoints become plain constructor calls.
val generateEntrypoints = tasks.register("generateEntrypoints") {
    inputs.file(modJar)
    outputs.dir(entrypointsDir)
    outputs.file(modIdFile)
    doLast {
        val json = zipTree(modJar).matching { include("fabric.mod.json") }.singleFile.readText()
        val meta = groovy.json.JsonSlurper().parseText(json) as Map<*, *>
        // The id names output files, so it must match Fabric Loader's own id syntax.
        val id = (meta["id"] as? String).orEmpty()
        require(Regex("[a-z][a-z0-9_-]{1,63}").matches(id)) { "invalid mod id $id" }
        val entrypoints = meta["entrypoints"] as? Map<*, *>
        // Only "main" initializers run; anything that needs more would load with behavior missing.
        require(meta["environment"] in listOf<Any?>(null, "*", "server")) { "$id is not a server mod" }
        require((entrypoints?.get("server") as? List<*>).isNullOrEmpty()) { "$id: server entrypoints are unsupported" }
        require((meta["mixins"] as? List<*>).isNullOrEmpty()) { "$id: mixins are unsupported" }
        require((meta["jars"] as? List<*>).isNullOrEmpty()) { "$id: nested jars are unsupported" }
        val main = (entrypoints?.get("main") as? List<*>).orEmpty()
        val calls = main.joinToString("\n") { entry ->
            val target = (if (entry is Map<*, *>) entry["value"] else entry) as String
            // shortcut: only class entrypoints; "Class::field" and adapters come when a mod in the corpus needs them.
            require("::" !in target) { "unsupported entrypoint $target" }
            "        new $target().onInitialize();"
        }
        val out = entrypointsDir.get().file("moddedmc/rt/Entrypoints.java").asFile
        out.parentFile.mkdirs()
        out.writeText("package moddedmc.rt;\n\nfinal class Entrypoints {\n    static void init() {\n$calls\n    }\n}\n")
        modIdFile.get().asFile.writeText(id)
    }
}
sourceSets.main { java.srcDir(entrypointsDir) }
tasks.compileJava {
    dependsOn(generateEntrypoints)
    options.release = 21
}

dependencies {
    implementation(teavm.libs.interop)
    implementation("com.mojang:brigadier:1.3.11")
    implementation(files(modJar))
}
teavm {
    c {
        mainClass = "moddedmc.rt.ModRuntime"
    }
}
