Feature: Numbered questions
  As a participant
  I want the questions to be numbered
  So that I can tell which question is meant

  Background:
    Given the Prono app is open

  Scenario: The questions are numbered in the order of the survey
    When I answer the feedback survey as "Sam Smith"
    Then I see the question "1. How was it"
    And I see the question "2. Any remarks (optional)"

  Scenario: The questions are still numbered in everyone's answers
    Given I answer the feedback survey as "Sam Smith"
    And I choose "Good" for "How was it"
    When I submit my answers
    Then I see the question "1. How was it"
    And I see the question "2. Any remarks"
