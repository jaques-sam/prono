Feature: Scores
  As a participant of a quiz
  I want to see how many answers everyone got right
  So that I know how well I did

  Background:
    Given the Prono app is open

  Scenario: The scores follow the submission, best first
    Given "Alice Adams" already got 2 answers of the quiz right from another device
    And "Bob Brown" already got 0 answers of the quiz right from another device
    And I answer the quiz as "Sam Smith"
    And I choose "Brussels" for "Capital of Belgium"
    And I choose "Brussels" for "Capital of France"
    When I submit my answers
    Then I see the score "1. Alice Adams: 2 of 2"
    And I see the score "2. Sam Smith: 1 of 2"
    And I see the score "3. Bob Brown: 0 of 2"
    And I see the score "2. Sam Smith: 1 of 2" below "1. Alice Adams: 2 of 2"
    And I see no error

  Scenario: The quiz does not show its correct answers while answering
    When I answer the quiz as "Sam Smith"
    Then I see the question "Capital of Belgium"
    And I see no scores

  Scenario: A survey without correct answers has no scores
    Given I am answering the survey as "Sam Smith"
    When I submit my answers
    Then I see everyone's answers
    And I see no scores

  Scenario: A survey with private results only shows my own score
    Given "Alice Adams" already got 2 answers of the private quiz right from another device
    And I answer the private quiz as "Sam Smith"
    And I choose "Seine" for "River through Paris"
    And I choose "Seine" for "River through London"
    When I submit my answers
    Then I see the score "Your score: 1 of 2"
    And I see no scores
    And I see no "Alice Adams" line
    And I see no error

  Scenario: My own score of a survey with private results is shown on another device
    Given "Alice Adams" already got 2 answers of the private quiz right from another device
    And "Sam Smith" already got 1 answers of the private quiz right from another device
    When I enter the name "Sam Smith"
    And I start the private quiz
    Then I see the score "Your score: 1 of 2"
    And I see no "Alice Adams" line
    And I see no error

  Scenario: A perfect score
    Given I answer the quiz as "Sam Smith"
    And I choose "Brussels" for "Capital of Belgium"
    And I choose "Paris" for "Capital of France"
    When I submit my answers
    Then I see the score "1. Sam Smith: 2 of 2"

  Scenario: A right answer gets a check mark in green
    Given I answer the quiz as "Sam Smith"
    And I choose "Brussels" for "Capital of Belgium"
    And I choose "Paris" for "Capital of France"
    When I submit my answers
    Then I see "✔ Your answer: Brussels" in green
    And I see "✔ Your answer: Paris" in green
    And I see no correct answers

  Scenario: A wrong answer gets a cross in red and the correct answer in green
    Given I answer the quiz as "Sam Smith"
    And I choose "Brussels" for "Capital of Belgium"
    And I choose "Brussels" for "Capital of France"
    When I submit my answers
    Then I see "✔ Your answer: Brussels" in green
    And I see "❌ Your answer: Brussels" in red
    And I see the option "Paris" in green
    And I see no "Correct answer" line
    And I see no error

  Scenario: The correct answers are not shown for a survey without them
    Given I am answering the survey as "Sam Smith"
    When I submit my answers
    Then I see everyone's answers
    And I see no correct answers
