package com.acme.examprep.scoring

/** A timed practice ("mock") exam a student sits before the real one. */
data class MockExam(val id: String, val questions: List<Question>, val passMark: Double)

data class Question(val id: String, val correctOption: Int, val weight: Double = 1.0)

fun mockExamScore(exam: MockExam, answers: Map<String, Int>): Double {
    val total = exam.questions.sumOf { it.weight }
    val earned = exam.questions
        .filter { answers[it.id] == it.correctOption }
        .sumOf { it.weight }
    return if (total == 0.0) 0.0 else earned / total
}

fun mockExamPassed(exam: MockExam, answers: Map<String, Int>): Boolean =
    mockExamScore(exam, answers) >= exam.passMark
