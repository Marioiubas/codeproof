plugins {
    kotlin("jvm") version "2.1.10"
    id("org.jetbrains.kotlinx.kover") version "0.9.1"
}

repositories { mavenCentral() }

dependencies {
    testImplementation(kotlin("test"))
}
