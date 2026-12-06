Feature: Long questions
  As a participant
  I want a long question to have the room it needs
  So that I can still see its answers and fields

  Background:
    Given the Prono app is open

  Scenario: A long question is shown above its options
    When I answer the long-question survey as "Sam Smith"
    Then a long question is shown above its options

  Scenario: A short question keeps its options next to it
    When I answer the long-question survey as "Sam Smith"
    Then a short question is shown next to its options

  Scenario: The options of a long question stay in the window
    When I answer the long-question survey as "Sam Smith"
    Then every option is fully visible

  Scenario: Code in a question is formatted as code
    When I answer the long-question survey as "Sam Smith"
    Then the code in a question is shown without its backticks

  Scenario: Code in an option is formatted as code
    When I answer the long-question survey as "Sam Smith"
    Then the code in an option is shown without its backticks
